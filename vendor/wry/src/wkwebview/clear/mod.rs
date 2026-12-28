//! The page in Apple's SwiftUI WebView (macOS 26 and later) instead of a
//! WKWebView. Its background can be hidden with public features, so a
//! see-through window keeps solid text. Clear.swift holds the Apple side.
//! Added for Exarca Agents; see vendor/README.md.
//!
//! Everything Tauri relies on for safety is unchanged and shared with the
//! WKWebView path: the init scripts, the `ipc` message handler and the custom
//! protocols that check each call's key and origin.

use std::{
  borrow::Cow,
  ffi::c_void,
  ptr::NonNull,
  sync::{Arc, Mutex},
};

use http::{Request, Response, header::CONTENT_LENGTH};
use objc2::{
  AllocAnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send,
  rc::Retained,
  runtime::{Bool, ProtocolObject},
};
use objc2_app_kit::{
  NSAutoresizingMaskOptions, NSDragOperation, NSDraggingDestination, NSDraggingInfo, NSView,
};
use objc2_foundation::{
  NSArray, NSData, NSHTTPURLResponse, NSMutableDictionary, NSObjectProtocol, NSPoint, NSString,
  NSURLRequest, ns_string,
};
use objc2_web_kit::{WKUserContentController, WKWebsiteDataStore};

use super::drag_drop::collect_paths;
use crate::{DragDropEvent, PageLoadEvent, RequestAsyncResponder};

type Protocol = Box<dyn Fn(crate::WebViewId, Request<Vec<u8>>, RequestAsyncResponder) + Send + Sync>;

unsafe extern "C" {
  fn exarca_clear_available() -> bool;
  fn exarca_clear_new(
    manager: *const c_void,
    store: *const c_void,
    schemes: *const c_void,
    inspectable: bool,
    context: *mut c_void,
    request: extern "C" fn(*mut c_void, isize, u64, *const c_void),
    event: extern "C" fn(*mut c_void, i32),
    navigate: extern "C" fn(*mut c_void, *const c_void) -> bool,
  ) -> *mut c_void;
  fn exarca_clear_free(page: *mut c_void);
  fn exarca_clear_view(page: *const c_void) -> *mut c_void;
  fn exarca_clear_load(page: *const c_void, request: *const c_void);
  fn exarca_clear_reload(page: *const c_void);
  fn exarca_clear_url(page: *const c_void) -> *mut c_void;
  fn exarca_clear_eval(page: *const c_void, script: *const c_void);
  fn exarca_clear_focus(page: *const c_void);
  fn exarca_clear_reply(id: u64, response: *const c_void, body: *const c_void);
}

/// The app asks for this page with an environment variable, set before Tauri starts.
pub(crate) fn wanted() -> bool {
  std::env::var_os("WRY_CLEAR_PAGE").is_some_and(|v| v == "1") && unsafe { exarca_clear_available() }
}

/// Settings this page can't honour. With one of them the older page is used,
/// so it's never dropped in silence. File inputs, page titles, downloads and
/// a script's result aren't there either; the app uses none of them.
pub(crate) fn can_show(attributes: &crate::WebViewAttributes) -> bool {
  attributes.html.is_none()
    && attributes.user_agent.is_none()
    && !attributes.javascript_disabled
    && attributes.proxy_config.is_none()
}

fn ptr<T: ?Sized>(object: &T) -> *const c_void {
  (object as *const T).cast()
}

struct Context {
  id: String,
  protocols: Vec<Protocol>,
  navigate: Option<Box<dyn Fn(String) -> bool>>,
  page_load: Option<Box<dyn Fn(PageLoadEvent, String)>>,
  process_died: Option<Box<dyn Fn()>>,
  /// Set while the page exists.
  page: std::cell::Cell<*mut c_void>,
  /// Scripts asked for before the page started loading.
  pending: Arc<Mutex<Option<Vec<String>>>>,
}

pub(crate) struct ClearWebView {
  page: *mut c_void,
  pub(crate) view: Retained<NSView>,
  drop_view: Retained<ClearDropView>,
  context: &'static Context,
  pending: Arc<Mutex<Option<Vec<String>>>>,
}

pub(crate) struct Handlers {
  pub id: String,
  pub protocols: Vec<(String, Protocol)>,
  pub navigate: Option<Box<dyn Fn(String) -> bool>>,
  pub page_load: Option<Box<dyn Fn(PageLoadEvent, String)>>,
  pub process_died: Option<Box<dyn Fn()>>,
  pub drag_drop: Option<Box<dyn Fn(DragDropEvent) -> bool>>,
  pub inspectable: bool,
}

impl ClearWebView {
  pub(crate) fn new(
    mtm: MainThreadMarker,
    manager: &WKUserContentController,
    store: &WKWebsiteDataStore,
    handlers: Handlers,
  ) -> Option<Self> {
    let (names, protocols): (Vec<String>, Vec<Protocol>) = handlers.protocols.into_iter().unzip();
    let pending = Arc::new(Mutex::new(Some(Vec::new())));
    // Never freed: a late callback from Apple's side may still use it. There
    // is one per window.
    let context: &'static Context = Box::leak(Box::new(Context {
      id: handlers.id,
      protocols,
      navigate: handlers.navigate,
      page_load: handlers.page_load,
      process_died: handlers.process_died,
      page: Default::default(),
      pending: pending.clone(),
    }));
    // SAFETY: the functions match Clear.swift, and this is the main thread.
    unsafe {
      let page = exarca_clear_new(
        ptr(manager),
        ptr(store),
        ptr(&*NSString::from_str(&names.join("\n"))),
        handlers.inspectable,
        (context as *const Context).cast_mut().cast(),
        on_request,
        on_event,
        on_navigate,
      );
      if page.is_null() {
        return None;
      }
      context.page.set(page);
      let view = Retained::retain(exarca_clear_view(page).cast::<NSView>())?;
      view.setAutoresizingMask(
        NSAutoresizingMaskOptions::ViewHeightSizable | NSAutoresizingMaskOptions::ViewWidthSizable,
      );
      let drop_view = ClearDropView::new(mtm, handlers.drag_drop);
      Some(Self { page, view, drop_view, context, pending })
    }
  }

  /// Fills `parent` with the page, and the view that catches dropped files over it.
  pub(crate) fn show_in(&self, parent: &NSView) {
    self.view.setFrame(parent.bounds());
    self.drop_view.setFrame(parent.bounds());
    parent.addSubview(&self.view);
    parent.addSubview(&self.drop_view);
  }

  pub(crate) fn load(&self, request: &NSURLRequest) {
    unsafe { exarca_clear_load(self.page, ptr(request)) }
  }

  pub(crate) fn reload(&self) {
    unsafe { exarca_clear_reload(self.page) }
  }

  pub(crate) fn url(&self) -> Option<String> {
    url_of(self.page)
  }

  pub(crate) fn eval(&self, script: &str) {
    if let Some(scripts) = &mut *self.pending.lock().unwrap() {
      scripts.push(script.into());
      return;
    }
    eval_in(self.page, script);
  }

  pub(crate) fn focus(&self) {
    unsafe { exarca_clear_focus(self.page) }
  }
}

impl Drop for ClearWebView {
  fn drop(&mut self) {
    self.drop_view.removeFromSuperview();
    self.context.page.set(std::ptr::null_mut());
    unsafe { exarca_clear_free(self.page) }
  }
}

fn url_of(page: *const c_void) -> Option<String> {
  // SAFETY: the string is handed over to us (or null).
  unsafe { Retained::from_raw(exarca_clear_url(page).cast::<NSString>()) }.map(|s| s.to_string())
}

fn eval_in(page: *const c_void, script: &str) {
  unsafe { exarca_clear_eval(page, ptr(&*NSString::from_str(script))) }
}

/// SAFETY of the three callbacks: `context` is the leaked Context, and Swift
/// calls them on the main thread with objects that live through the call.
extern "C" fn on_event(context: *mut c_void, event: i32) {
  let context = unsafe { &*context.cast::<Context>() };
  let page = context.page.get();
  if page.is_null() {
    return;
  }
  let load = match event {
    0 => PageLoadEvent::Started,
    1 => PageLoadEvent::Finished,
    _ => {
      if let Some(handler) = &context.process_died {
        handler();
      }
      return;
    }
  };
  if let Some(handler) = &context.page_load {
    handler(load, url_of(page).unwrap_or_default());
  }
  if event == 0 {
    let scripts = context.pending.lock().unwrap().take();
    for script in scripts.into_iter().flatten() {
      eval_in(page, &script);
    }
  }
}

extern "C" fn on_navigate(context: *mut c_void, url: *const c_void) -> bool {
  let context = unsafe { &*context.cast::<Context>() };
  let url = unsafe { &*url.cast::<NSString>() }.to_string();
  context.navigate.as_ref().is_none_or(|allow| allow(url))
}

extern "C" fn on_request(context: *mut c_void, index: isize, id: u64, request: *const c_void) {
  let context = unsafe { &*context.cast::<Context>() };
  let request = unsafe { &*request.cast::<NSURLRequest>() };
  let url = request.URL().and_then(|u| u.absoluteString()).map(|s| s.to_string()).unwrap_or_default();
  let reply_url = url.clone();
  let responder: Box<dyn FnOnce(Response<Cow<'static, [u8]>>)> =
    Box::new(move |response| reply(id, &reply_url, response));
  match (context.protocols.get(index as usize), read_request(&url, request)) {
    (Some(protocol), Ok(request)) => protocol(&context.id, request, RequestAsyncResponder { responder }),
    _ => {
      let mut not_found = Response::new(Cow::Borrowed(&[][..]));
      *not_found.status_mut() = http::StatusCode::NOT_FOUND;
      responder(not_found);
    }
  }
}

fn read_request(url: &str, request: &NSURLRequest) -> http::Result<Request<Vec<u8>>> {
  let method = request.HTTPMethod().map(|m| m.to_string()).unwrap_or_else(|| "GET".into());
  let mut builder = Request::builder().uri(url).method(method.as_str());
  if let Some(headers) = request.allHTTPHeaderFields() {
    for name in headers.allKeys().iter() {
      if let Some(value) = headers.objectForKey(&name) {
        builder = builder.header(name.to_string(), value.to_string());
      }
    }
  }
  let mut body = Vec::new();
  if let Some(data) = request.HTTPBody() {
    body = data.to_vec();
  } else if let Some(stream) = request.HTTPBodyStream() {
    stream.open();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
      let n = unsafe { stream.read_maxLength(NonNull::new(buf.as_mut_ptr()).unwrap(), buf.len()) };
      if n <= 0 {
        break;
      }
      body.extend_from_slice(&buf[..n as usize]);
    }
    stream.close();
  }
  builder.body(body)
}

fn reply(id: u64, url: &str, response: Response<Cow<'static, [u8]>>) {
  let headers = NSMutableDictionary::<NSString, NSString>::new();
  let length = response.body().len().to_string();
  headers.insert(&*NSString::from_str(CONTENT_LENGTH.as_str()), &*NSString::from_str(&length));
  for (name, value) in response.headers() {
    if let Ok(value) = value.to_str() {
      headers.insert(&*NSString::from_str(name.as_str()), &*NSString::from_str(value));
    }
  }
  let Some(url) = objc2_foundation::NSURL::URLWithString(&NSString::from_str(url)) else { return };
  let status = response.status().as_u16() as isize;
  let Some(head) = NSHTTPURLResponse::initWithURL_statusCode_HTTPVersion_headerFields(
    NSHTTPURLResponse::alloc(),
    &url,
    status,
    Some(ns_string!("HTTP/1.1")),
    Some(&headers),
  ) else {
    return;
  };
  let body = match response.into_body() {
    Cow::Owned(bytes) => NSData::from_vec(bytes),
    Cow::Borrowed(bytes) => NSData::with_bytes(bytes),
  };
  // SAFETY: Swift takes its own hold of both objects.
  unsafe { exarca_clear_reply(id, ptr(&*head), ptr(&*body)) }
}

pub(crate) struct ClearDropViewIvars {
  handler: Option<Box<dyn Fn(DragDropEvent) -> bool>>,
}

define_class!(
  /// Lies over the page and catches files dropped on the window, because the
  /// app needs their paths and Apple's view doesn't give them. Clicks and
  /// everything else go through to the page.
  #[unsafe(super(NSView))]
  #[thread_kind = MainThreadOnly]
  #[ivars = ClearDropViewIvars]
  pub(crate) struct ClearDropView;

  impl ClearDropView {
    #[unsafe(method(hitTest:))]
    fn hit_test(&self, _point: NSPoint) -> *mut NSView {
      std::ptr::null_mut()
    }
  }

  unsafe impl NSObjectProtocol for ClearDropView {}

  unsafe impl NSDraggingDestination for ClearDropView {
    #[unsafe(method(draggingEntered:))]
    fn dragging_entered(&self, info: &ProtocolObject<dyn NSDraggingInfo>) -> NSDragOperation {
      let paths = unsafe { collect_paths(info) };
      self.send(DragDropEvent::Enter { paths, position: self.position(info) })
    }

    #[unsafe(method(draggingUpdated:))]
    fn dragging_updated(&self, info: &ProtocolObject<dyn NSDraggingInfo>) -> NSDragOperation {
      self.send(DragDropEvent::Over { position: self.position(info) })
    }

    #[unsafe(method(performDragOperation:))]
    fn perform_drag_operation(&self, info: &ProtocolObject<dyn NSDraggingInfo>) -> Bool {
      let paths = unsafe { collect_paths(info) };
      let taken = self.send(DragDropEvent::Drop { paths, position: self.position(info) });
      Bool::new(taken != NSDragOperation::None)
    }

    #[unsafe(method(draggingExited:))]
    fn dragging_exited(&self, _info: Option<&ProtocolObject<dyn NSDraggingInfo>>) {
      self.send(DragDropEvent::Leave);
    }
  }
);

impl ClearDropView {
  fn new(mtm: MainThreadMarker, handler: Option<Box<dyn Fn(DragDropEvent) -> bool>>) -> Retained<Self> {
    let catches = handler.is_some();
    let this = Self::alloc(mtm).set_ivars(ClearDropViewIvars { handler });
    let this: Retained<Self> = unsafe { msg_send![super(this), init] };
    this.setAutoresizingMask(
      NSAutoresizingMaskOptions::ViewHeightSizable | NSAutoresizingMaskOptions::ViewWidthSizable,
    );
    if catches {
      let files = unsafe { objc2_app_kit::NSPasteboardTypeFileURL };
      this.registerForDraggedTypes(&NSArray::from_slice(&[files]));
    }
    this
  }

  fn position(&self, info: &ProtocolObject<dyn NSDraggingInfo>) -> (i32, i32) {
    let at = info.draggingLocation();
    (at.x as i32, (self.frame().size.height - at.y) as i32)
  }

  fn send(&self, event: DragDropEvent) -> NSDragOperation {
    match &self.ivars().handler {
      Some(handler) if handler(event) => NSDragOperation::Copy,
      _ => NSDragOperation::None,
    }
  }
}
