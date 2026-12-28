// Keeps the picked app icon in the Dock while the app is closed.
//
// The Dock itself loads this small plug-in (NSDockTilePlugIn in Info.plist),
// so it only reads the name of the icon the app saved and shows that picture
// from the app's own Resources. No name means the app's normal icon.
// Built by scripts/dock-plugin.sh.

#import <Cocoa/Cocoa.h>

@interface ExarcaDockIcon : NSObject <NSDockTilePlugIn>
@property(strong) NSDockTile *tile;
@end

@implementation ExarcaDockIcon

/// The app this plug-in is in: X.app/Contents/PlugIns/This.docktileplugin.
- (NSBundle *)app {
  NSURL *here = [NSBundle bundleForClass:self.class].bundleURL.URLByStandardizingPath;
  return [NSBundle bundleWithURL:here.URLByDeletingLastPathComponent.URLByDeletingLastPathComponent.URLByDeletingLastPathComponent];
}

/// Called with nothing when the app leaves the Dock.
- (void)setDockTile:(NSDockTile *)tile {
  NSDistributedNotificationCenter *news = NSDistributedNotificationCenter.defaultCenter;
  [news removeObserver:self];
  self.tile = tile;
  NSString *app = self.app.bundleIdentifier;
  if (!tile || !app) return;
  // The app says so when another icon is picked (src-tauri/src/look.rs).
  [news addObserver:self
             selector:@selector(show)
                 name:[app stringByAppendingString:@".dock-icon"]
               object:nil
   suspensionBehavior:NSNotificationSuspensionBehaviorDeliverImmediately];
  [self show];
}

- (NSImage *)picked {
  NSBundle *app = self.app;
  CFStringRef domain = (__bridge CFStringRef)app.bundleIdentifier;
  CFPreferencesAppSynchronize(domain);
  id name = CFBridgingRelease(CFPreferencesCopyAppValue(CFSTR("DockIcon"), domain));
  // Only a plain name, so it can't lead to a file elsewhere.
  if (![name isKindOfClass:NSString.class] || [name rangeOfString:@"\\A[a-z-]+\\z" options:NSRegularExpressionSearch].location == NSNotFound) return nil;
  NSString *file = [app pathForResource:name ofType:@"icns" inDirectory:@"icons"];
  return file ? [[NSImage alloc] initWithContentsOfFile:file] : nil;
}

- (void)show {
  NSDockTile *tile = self.tile;
  if (!tile) return;
  NSImage *image = [self picked];
  NSImageView *view = nil;
  if (image) {
    view = [[NSImageView alloc] initWithFrame:NSMakeRect(0, 0, tile.size.width, tile.size.height)];
    view.imageScaling = NSImageScaleProportionallyUpOrDown;
    view.image = image;
  }
  tile.contentView = view;
  [tile display];
}

@end
