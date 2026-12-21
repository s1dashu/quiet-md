// The floor for launch-* (docs/performance/launch-floor.md): the least a Mac app can do between exec and a
// window on screen, timed by run.py exactly as Quiet is (qperf.dylib injected, winguard).
//   metal   an NSWindow of Quiet's size whose view is a CAMetalLayer, one white frame handed to the GPU
//           (presentDrawable:, as GPUI does) as soon as the app has launched: a GPU-drawn app's first frame
//   appkit  the same window with an AppKit label in it, drawn by the system (winguard's `window` only)
//   early   metal's window and frame, made in main before the app runs (before finishLaunching): how early
//           AppKit lets a window show at all
// mkcontrol.sh builds them into bundles run.py takes (the binary is called quiet_md, as it expects).
#import <Cocoa/Cocoa.h>
#import <Metal/Metal.h>
#import <QuartzCore/QuartzCore.h>

@interface Delegate : NSObject <NSApplicationDelegate>
@property NSWindow *window;
@end
@implementation Delegate
- (void)applicationDidFinishLaunching:(NSNotification *)n {
    if (strcmp(CONTROL_KIND, "early") != 0) [self show];
}
- (void)show {
    BOOL metal = strcmp(CONTROL_KIND, "appkit") != 0;
    self.window = [[NSWindow alloc] initWithContentRect:NSMakeRect(0, 0, 1280, 800)
        styleMask:NSWindowStyleMaskTitled | NSWindowStyleMaskClosable | NSWindowStyleMaskResizable | NSWindowStyleMaskMiniaturizable
        backing:NSBackingStoreBuffered defer:NO];
    self.window.title = @"Control";
    NSView *v = [[NSView alloc] initWithFrame:NSMakeRect(0, 0, 1280, 800)];
    CAMetalLayer *layer = nil;
    if (metal) {
        layer = [CAMetalLayer layer];
        layer.device = MTLCreateSystemDefaultDevice();
        layer.pixelFormat = MTLPixelFormatBGRA8Unorm;
        v.wantsLayer = YES; v.layer = layer;
        layer.contentsScale = self.window.backingScaleFactor;
        layer.drawableSize = CGSizeMake(1280 * layer.contentsScale, 800 * layer.contentsScale);
    } else {
        NSTextField *label = [NSTextField labelWithString:@"Hello"];
        label.frame = NSMakeRect(40, 700, 200, 24);
        [v addSubview:label];
    }
    self.window.contentView = v;
    [self.window makeKeyAndOrderFront:nil];
    if (metal) {
        id<MTLCommandQueue> q = [layer.device newCommandQueue];
        id<CAMetalDrawable> d = [layer nextDrawable];
        MTLRenderPassDescriptor *p = [MTLRenderPassDescriptor renderPassDescriptor];
        p.colorAttachments[0].texture = d.texture;
        p.colorAttachments[0].loadAction = MTLLoadActionClear;
        p.colorAttachments[0].clearColor = MTLClearColorMake(1, 1, 1, 1);
        p.colorAttachments[0].storeAction = MTLStoreActionStore;
        id<MTLCommandBuffer> b = [q commandBuffer];
        [[b renderCommandEncoderWithDescriptor:p] endEncoding];
        [b presentDrawable:d];
        [b commit];
    }
}
@end

int main(int argc, const char **argv) {
    @autoreleasepool {
        NSApplication *app = [NSApplication sharedApplication];
        app.activationPolicy = NSApplicationActivationPolicyRegular;
        Delegate *d = [Delegate new];
        app.delegate = d;
        if (strcmp(CONTROL_KIND, "early") == 0) [d show];
        [app run];
    }
    return 0;
}
