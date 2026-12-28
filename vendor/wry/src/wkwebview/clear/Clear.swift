// The page in Apple's own SwiftUI WebView (macOS 26 and later), whose
// background can be hidden with public features. Added for Exarca Agents; see
// vendor/README.md. clear/mod.rs is the only caller: every function here runs
// on the main thread, except exarca_clear_reply.

import AppKit
import SwiftUI
import WebKit

public typealias Context = UnsafeMutableRawPointer
/// (context, index of the scheme, id to answer with, NSURLRequest)
public typealias OnRequest = @convention(c) (Context, Int, UInt64, UnsafeRawPointer) -> Void
/// (context, 0 = page started, 1 = page finished, 2 = the web process died)
public typealias OnEvent = @convention(c) (Context, Int32) -> Void
/// (context, NSString of the address) -> may the page go there?
public typealias OnNavigate = @convention(c) (Context, UnsafeRawPointer) -> Bool

private struct Callbacks: @unchecked Sendable {
  let context: Context
  let request: OnRequest
  let event: OnEvent
  let navigate: OnNavigate
}

private func borrowed<T: AnyObject>(_ p: UnsafeRawPointer, as: T.Type) -> T {
  Unmanaged<T>.fromOpaque(p).takeUnretainedValue()
}

// MARK: Answers to the page's requests (tauri:// files and ipc:// calls)

@available(macOS 26.0, *)
private final class Replies: @unchecked Sendable {
  typealias Reply = AsyncThrowingStream<URLSchemeTaskResult, any Error>.Continuation
  static let shared = Replies()
  private let lock = NSLock()
  private var waiting: [UInt64: Reply] = [:]
  private var next: UInt64 = 0

  func add(_ reply: Reply) -> UInt64 {
    lock.lock()
    defer { lock.unlock() }
    next += 1
    waiting[next] = reply
    return next
  }

  func take(_ id: UInt64) -> Reply? {
    lock.lock()
    defer { lock.unlock() }
    return waiting.removeValue(forKey: id)
  }
}

@available(macOS 26.0, *)
private struct SchemeHandler: URLSchemeHandler {
  let index: Int
  let callbacks: Callbacks

  func reply(for request: URLRequest) -> AsyncThrowingStream<URLSchemeTaskResult, any Error> {
    AsyncThrowingStream { reply in
      let id = Replies.shared.add(reply)
      // The page gave up on it: a late answer then finds nothing to answer.
      reply.onTermination = { _ in _ = Replies.shared.take(id) }
      let ask = {
        let object = request as NSURLRequest
        withExtendedLifetime(object) {
          callbacks.request(callbacks.context, index, id, Unmanaged.passUnretained(object).toOpaque())
        }
      }
      if Thread.isMainThread { ask() } else { DispatchQueue.main.async(execute: ask) }
    }
  }
}

/// Answers a request. Any thread. An id that's gone is ignored.
@_cdecl("exarca_clear_reply")
public func exarcaClearReply(_ id: UInt64, _ response: UnsafeRawPointer, _ body: UnsafeRawPointer) {
  guard #available(macOS 26.0, *), let reply = Replies.shared.take(id) else { return }
  reply.yield(.response(borrowed(response, as: URLResponse.self)))
  reply.yield(.data(borrowed(body, as: NSData.self) as Data))
  reply.finish()
}

// MARK: The page

@available(macOS 26.0, *)
private struct Decider: WebPage.NavigationDeciding {
  let callbacks: Callbacks

  mutating func decidePolicy(
    for action: WebPage.NavigationAction, preferences: inout WebPage.NavigationPreferences
  ) async -> WKNavigationActionPolicy {
    guard let address = action.request.url?.absoluteString, !action.shouldPerformDownload else { return .cancel }
    let text = address as NSString
    return withExtendedLifetime(text) {
      callbacks.navigate(callbacks.context, Unmanaged.passUnretained(text).toOpaque()) ? .allow : .cancel
    }
  }
}

@available(macOS 26.0, *)
private struct ClearView: View {
  let page: WebPage

  var body: some View {
    WebView(page)
      .webViewContentBackground(.hidden)
      .webViewBackForwardNavigationGestures(.disabled)
      .webViewMagnificationGestures(.disabled)
      .ignoresSafeArea()
  }
}

@available(macOS 26.0, *)
@MainActor
private final class ClearPage {
  let page: WebPage
  let view: NSHostingView<ClearView>
  private var events: Task<Void, Never>?

  init(
    manager: WKUserContentController, store: WKWebsiteDataStore, schemes: [String], inspectable: Bool, callbacks: Callbacks
  ) {
    var config = WebPage.Configuration()
    config.userContentController = manager
    config.websiteDataStore = store
    config.upgradeKnownHostsToHTTPS = false
    // The app records sound itself, so the page never needs the microphone or camera.
    config.deviceSensorAuthorization = WebPage.DeviceSensorAuthorization(decision: .deny)
    for (index, name) in schemes.enumerated() {
      if let scheme = URLScheme(name) {
        config.urlSchemeHandlers[scheme] = SchemeHandler(index: index, callbacks: callbacks)
      }
    }
    page = WebPage(configuration: config, navigationDecider: Decider(callbacks: callbacks))
    page.isInspectable = inspectable
    view = NSHostingView(rootView: ClearView(page: page))
    view.safeAreaRegions = []
    view.sizingOptions = []
    let page = page
    var navigations = page.navigations
    events = Task { @MainActor in
      while !Task.isCancelled {
        do {
          for try await event in navigations {
            // An event that was already on its way when the page closed.
            if Task.isCancelled { return }
            switch event {
            case .committed: callbacks.event(callbacks.context, 0)
            case .finished: callbacks.event(callbacks.context, 1)
            default: break
            }
          }
          return
        } catch {
          if Task.isCancelled { return }
          NSLog("page: \(error)")
          navigations = page.navigations
          if case WebPage.NavigationError.webContentProcessTerminated = error {
            callbacks.event(callbacks.context, 2)
          }
        }
      }
    }
  }

  func close() {
    events?.cancel()
    page.stopLoading()
    view.removeFromSuperview()
  }

  /// Tab stops at buttons and links too, as in the older page. WebPage has no
  /// setting for it, so this looks for the WKWebView it shows. If a later
  /// macOS shows something else, Tab just goes to text fields only.
  func tabThroughButtons() {
    func find(in view: NSView) -> WKWebView? {
      for child in view.subviews {
        if let web = child as? WKWebView ?? find(in: child) { return web }
      }
      return nil
    }
    if let web = find(in: view) {
      web.configuration.preferences.tabFocusesLinks = true
    } else {
      NSLog("page: Tab will skip buttons and links")
    }
  }

  /// The view inside that takes the keyboard.
  func keyView(in view: NSView) -> NSView? {
    for child in view.subviews {
      if let found = keyView(in: child) { return found }
      if child.acceptsFirstResponder { return child }
    }
    return nil
  }
}

@available(macOS 26.0, *)
@MainActor
private func clearPage(_ p: UnsafeRawPointer) -> ClearPage { borrowed(p, as: ClearPage.self) }

@_cdecl("exarca_clear_available")
public func exarcaClearAvailable() -> Bool {
  if #available(macOS 26.0, *) { true } else { false }
}

/// Returns the page, owned by the caller (exarca_clear_free), or null before macOS 26.
/// `schemes` is an NSString with one name per line.
@_cdecl("exarca_clear_new")
public func exarcaClearNew(
  _ manager: UnsafeRawPointer, _ store: UnsafeRawPointer, _ schemes: UnsafeRawPointer, _ inspectable: Bool,
  _ context: Context, _ request: @escaping OnRequest, _ event: @escaping OnEvent, _ navigate: @escaping OnNavigate
) -> UnsafeMutableRawPointer? {
  guard #available(macOS 26.0, *) else { return nil }
  return MainActor.assumeIsolated {
    let page = ClearPage(
      manager: borrowed(manager, as: WKUserContentController.self),
      store: borrowed(store, as: WKWebsiteDataStore.self),
      schemes: (borrowed(schemes, as: NSString.self) as String).split(separator: "\n").map(String.init),
      inspectable: inspectable,
      callbacks: Callbacks(context: context, request: request, event: event, navigate: navigate))
    return Unmanaged.passRetained(page).toOpaque()
  }
}

@_cdecl("exarca_clear_free")
public func exarcaClearFree(_ p: UnsafeMutableRawPointer) {
  guard #available(macOS 26.0, *) else { return }
  MainActor.assumeIsolated {
    clearPage(p).close()
    Unmanaged<ClearPage>.fromOpaque(p).release()
  }
}

/// The NSView to put in the window. It lives as long as the page.
@_cdecl("exarca_clear_view")
public func exarcaClearView(_ p: UnsafeRawPointer) -> UnsafeMutableRawPointer? {
  guard #available(macOS 26.0, *) else { return nil }
  return MainActor.assumeIsolated { Unmanaged.passUnretained(clearPage(p).view).toOpaque() }
}

@_cdecl("exarca_clear_load")
public func exarcaClearLoad(_ p: UnsafeRawPointer, _ request: UnsafeRawPointer) {
  guard #available(macOS 26.0, *) else { return }
  MainActor.assumeIsolated {
    _ = clearPage(p).page.load(borrowed(request, as: NSURLRequest.self) as URLRequest)
  }
}

@_cdecl("exarca_clear_reload")
public func exarcaClearReload(_ p: UnsafeRawPointer) {
  guard #available(macOS 26.0, *) else { return }
  MainActor.assumeIsolated { _ = clearPage(p).page.reload() }
}

/// The page's address as an NSString the caller owns, or null.
@_cdecl("exarca_clear_url")
public func exarcaClearUrl(_ p: UnsafeRawPointer) -> UnsafeMutableRawPointer? {
  guard #available(macOS 26.0, *) else { return nil }
  return MainActor.assumeIsolated {
    guard let url = clearPage(p).page.url else { return nil }
    return Unmanaged.passRetained(url.absoluteString as NSString).toOpaque()
  }
}

/// Runs a script. Scripts start in the order they're given.
@_cdecl("exarca_clear_eval")
public func exarcaClearEval(_ p: UnsafeRawPointer, _ script: UnsafeRawPointer) {
  guard #available(macOS 26.0, *) else { return }
  let text = borrowed(script, as: NSString.self) as String
  MainActor.assumeIsolated {
    let page = clearPage(p).page
    Task { @MainActor in
      do { _ = try await page.callJavaScript(text) } catch { NSLog("page script: \(error)") }
    }
  }
}

@_cdecl("exarca_clear_focus")
public func exarcaClearFocus(_ p: UnsafeRawPointer) {
  guard #available(macOS 26.0, *) else { return }
  MainActor.assumeIsolated {
    let page = clearPage(p)
    page.view.layoutSubtreeIfNeeded()
    page.tabThroughButtons()
    page.view.window?.makeFirstResponder(page.keyView(in: page.view) ?? page.view)
  }
}
