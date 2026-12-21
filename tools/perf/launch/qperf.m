// qperf: frame and input timing injected into any Quiet build (DYLD_INSERT_LIBRARIES), so
// release builds of every version are measured the same way without devtools. See README.md.
//
// Times are milliseconds since the process started (the kernel's exec time), written as
// lines `qperf <event> t=<ms> ...` to $QPERF_LOG:
//   order      the first window ordered on screen
//   commit     a frame handed to the GPU (presentDrawable:); work= the main thread's time on it: since it
//              last woke (a run-loop observer) or since the previous frame, whichever came later
//   presented  that frame's presentedTime: when it reached the display (Metal's own clock)
//   thumb      a downscaled copy of that frame, written to $QPERF_DIR (with QPERF_CAPTURE=<max frames>)
//   probe      an input event sent (QPERF_PROBE=scroll|type|keys|drag|hover), when it was queued and when
//              the main thread ran it: a busy main thread delays it as it would the user's input.
//   profile    with QPERF_PROFILE=<ms>, QPERF_PROFILE_OUT: the main thread's stacks from exec (profile.py)
//   tick       a display-link callback on the main thread (GPUI draws a frame in one when something
//              changed): when it began and how long it took (ms=). A tick that drew is a frame's
//              main-thread work; ticks that drew nothing are the display link left running.
// Build: clang -dynamiclib -fobjc-arc -framework Cocoa -framework Metal -framework QuartzCore qperf.m -o qperf.dylib
#import <Cocoa/Cocoa.h>
#import <Metal/Metal.h>
#import <QuartzCore/QuartzCore.h>
#import <objc/runtime.h>
#import <mach/mach_time.h>
#import <mach/thread_policy.h>
#import <mach/thread_act.h>
#import <sys/sysctl.h>
#import <dlfcn.h>
#import <pthread.h>
#import <mach-o/dyld.h>
#import <fcntl.h>
#import <unistd.h>

static int logfd = -1;
static double start_epoch, mach_to_epoch, tick_s;
static int capture_max, captured, scale = 4;
static NSString *dir;
static dispatch_queue_t writer;
static long frames;

static double epoch_now(void) { struct timeval tv; gettimeofday(&tv, NULL); return tv.tv_sec + tv.tv_usec / 1e6; }
static double mach_s(void) { return mach_absolute_time() * tick_s; }
/// ms since exec for a mach-clock time in seconds (CACurrentMediaTime, presentedTime).
static double rel(double m) { return (m + mach_to_epoch - start_epoch) * 1e3; }
static double now_rel(void) { return rel(mach_s()); }

static void emit(NSString *line) {
    if (logfd < 0) return;
    NSData *d = [[line stringByAppendingString:@"\n"] dataUsingEncoding:NSUTF8StringEncoding];
    write(logfd, d.bytes, d.length);
}

static NSWindow *main_window(void) {
    NSWindow *best = nil;
    for (NSWindow *w in NSApp.windows)
        if (w.isVisible && w.frame.size.width > 300 && (!best || w.frame.size.width * w.frame.size.height > best.frame.size.width * best.frame.size.height)) best = w;
    return best;
}

// MARK: frames

static void capture(id<MTLCommandBuffer> cb, id<CAMetalDrawable> drawable, long n) {
    id<MTLTexture> tex = drawable.texture;
    if (tex.framebufferOnly || tex.pixelFormat != MTLPixelFormatBGRA8Unorm) {
        emit([NSString stringWithFormat:@"qperf nocapture n=%ld fbonly=%d fmt=%lu", n, tex.framebufferOnly, (unsigned long)tex.pixelFormat]);
        return;
    }
    NSUInteger w = tex.width, h = tex.height;
    id<MTLBuffer> buf = [cb.device newBufferWithLength:w * h * 4 options:MTLResourceStorageModeShared];
    id<MTLBlitCommandEncoder> blit = [cb blitCommandEncoder];
    [blit copyFromTexture:tex sourceSlice:0 sourceLevel:0 sourceOrigin:MTLOriginMake(0, 0, 0) sourceSize:MTLSizeMake(w, h, 1)
                 toBuffer:buf destinationOffset:0 destinationBytesPerRow:w * 4 destinationBytesPerImage:w * h * 4];
    [blit endEncoding];
    [cb addCompletedHandler:^(id<MTLCommandBuffer> _) {
        dispatch_async(writer, ^{
            NSUInteger ow = w / scale, oh = h / scale;
            NSMutableData *out = [NSMutableData dataWithLength:ow * oh * 3];
            const uint8_t *src = buf.contents; uint8_t *dst = out.mutableBytes;
            for (NSUInteger y = 0; y < oh; y++)
                for (NSUInteger x = 0; x < ow; x++) {
                    const uint8_t *p = src + ((y * scale) * w + x * scale) * 4;
                    uint8_t *q = dst + (y * ow + x) * 3;
                    q[0] = p[2]; q[1] = p[1]; q[2] = p[0];
                }
            NSString *file = [dir stringByAppendingPathComponent:[NSString stringWithFormat:@"f%05ld.rgb", n]];
            [out writeToFile:file atomically:NO];
            emit([NSString stringWithFormat:@"qperf thumb n=%ld w=%lu h=%lu", n, (unsigned long)ow, (unsigned long)oh]);
        });
    }];
}

static char target_key;

/// Remembers each display-link drawable's target presentation time.
static void hook_display_link(void) {
    Class cls = NSClassFromString(@"CAMetalDisplayLinkUpdate");
    SEL sel = @selector(drawable);
    Method m = cls ? class_getInstanceMethod(cls, sel) : NULL;
    if (!m) return;
    typedef id (*Fn)(id, SEL);
    Fn orig = (Fn)method_getImplementation(m);
    method_setImplementation(m, imp_implementationWithBlock(^id(id self) {
        id d = orig(self, sel);
        if (d) objc_setAssociatedObject(d, &target_key, @([self targetPresentationTimestamp]), OBJC_ASSOCIATION_RETAIN);
        return d;
    }));
}

static double last_wake, last_commit;
static id<MTLCommandBuffer> last_main_commit;
static void watch_main_wakes(void) {
    CFRunLoopObserverRef o = CFRunLoopObserverCreateWithHandler(NULL, kCFRunLoopAfterWaiting, true, 0, ^(CFRunLoopObserverRef _, CFRunLoopActivity a) {
        last_wake = mach_s(); });
    CFRunLoopAddObserver(CFRunLoopGetMain(), o, kCFRunLoopCommonModes);
}

static char presented_key;
static void on_present(id<MTLCommandBuffer> cb, id<CAMetalDrawable> drawable) {
    objc_setAssociatedObject(drawable, &presented_key, @YES, OBJC_ASSOCIATION_RETAIN);
    long n = ++frames;
    id<MTLTexture> tex = drawable.texture;
    double now = mach_s(), work = (now - MAX(last_wake, last_commit)) * 1e3;
    last_commit = now;
    emit([NSString stringWithFormat:@"qperf commit n=%ld t=%.2f w=%lu h=%lu layer=%p work=%.3f", n, rel(now), (unsigned long)tex.width, (unsigned long)tex.height, drawable.layer, work]);
    // Drawables a CAMetalDisplayLink hands out report no presentedTime (always 0 here), so the
    // frame's time is when the GPU finished it (`done`), and the display link's target time for it
    // (`target`) when it came from one: it is on the display at the first refresh after both.
    NSNumber *target = objc_getAssociatedObject(drawable, &target_key);
    [cb addCompletedHandler:^(id<MTLCommandBuffer> c) {
        emit([NSString stringWithFormat:@"qperf done n=%ld t=%.2f target=%.2f", n, rel(c.GPUEndTime), target ? rel(target.doubleValue) : -1]);
    }];
    [drawable addPresentedHandler:^(id<MTLDrawable> d) {
        double p = d.presentedTime;
        emit(p > 0 ? [NSString stringWithFormat:@"qperf presented n=%ld t=%.2f", n, rel(p)]
                   : [NSString stringWithFormat:@"qperf unpresented n=%ld", n]);
    }];
    if (captured < capture_max) { captured++; capture(cb, drawable, n); }
}

/// A frame presented in a Core Animation transaction (GPUI's first frame of a window, and frames while
/// it resizes: `draw_in_transaction`) goes by `[drawable present]` after its command buffer was
/// committed, not by presentDrawable:. Logged as a commit too (no `done`: its time on the display is
/// the presented handler's). presentDrawable: presents by the same method later: those are skipped.
static void hook_drawable_present(void) {
    Class cls = NSClassFromString(@"CAMetalDrawable");
    SEL sel = @selector(present);
    Method m = cls ? class_getInstanceMethod(cls, sel) : NULL;
    if (!m) return;
    typedef void (*Fn)(id, SEL);
    Fn orig = (Fn)method_getImplementation(m);
    method_setImplementation(m, imp_implementationWithBlock(^(id<CAMetalDrawable> self) {
        if ([NSThread isMainThread] && !objc_getAssociatedObject(self, &presented_key)) {
            objc_setAssociatedObject(self, &presented_key, @YES, OBJC_ASSOCIATION_RETAIN);
            long n = ++frames;
            double now = mach_s(), work = (now - MAX(last_wake, last_commit)) * 1e3;
            last_commit = now;
            emit([NSString stringWithFormat:@"qperf commit n=%ld t=%.2f w=%lu h=%lu layer=%p work=%.3f tx=1", n, rel(now), (unsigned long)self.texture.width, (unsigned long)self.texture.height, self.layer, work]);
            [self addPresentedHandler:^(id<MTLDrawable> d) {
                double p = d.presentedTime;
                emit(p > 0 ? [NSString stringWithFormat:@"qperf presented n=%ld t=%.2f", n, rel(p)]
                           : [NSString stringWithFormat:@"qperf unpresented n=%ld", n]);
            }];
            if (captured < capture_max) {
                // read back on a queue of its own once the frame's own command buffer is done
                static id<MTLCommandQueue> q;
                if (!q) q = [self.texture.device newCommandQueue];
                [last_main_commit waitUntilCompleted];
                id<MTLCommandBuffer> c = [q commandBuffer];
                captured++; capture(c, self, n);
                [c commit];
            }
        }
        orig(self, sel);
    }));
}

/// GPUI paces frames with an NSView's CADisplayLink (macOS 14+): the target it hands the view is
/// an object of its own class (`DisplayLinkTarget`), whose callback draws. That callback is timed.
static NSMutableSet *tick_hooked;
static void hook_tick_target(id target, SEL sel) {
    Class cls = object_getClass(target);
    NSString *key = [NSString stringWithFormat:@"%s %s", class_getName(cls), sel_getName(sel)];
    if ([tick_hooked containsObject:key]) return;
    [tick_hooked addObject:key];
    Method m = class_getInstanceMethod(cls, sel);
    if (!m) return;
    typedef void (*Fn)(id, SEL, id);
    Fn orig = (Fn)method_getImplementation(m);
    class_replaceMethod(cls, sel, imp_implementationWithBlock(^(id self, id link) {
        double t0 = mach_s();
        orig(self, sel, link);
        double t1 = mach_s();
        emit([NSString stringWithFormat:@"qperf tick t=%.2f ms=%.3f", rel(t0), (t1 - t0) * 1e3]);
    }), method_getTypeEncoding(m));
}
static void hook_ticks(void) {
    tick_hooked = [NSMutableSet set];
    SEL sel = NSSelectorFromString(@"displayLinkWithTarget:selector:");
    Method m = class_getInstanceMethod([NSView class], sel);
    if (!m) return;
    typedef id (*Fn)(id, SEL, id, SEL);
    Fn orig = (Fn)method_getImplementation(m);
    method_setImplementation(m, imp_implementationWithBlock(^id(id self, id target, SEL s) {
        hook_tick_target(target, s);
        return orig(self, sel, target, s);
    }));
}

static NSMutableSet *hooked;
static void hook_command_buffer(Class cls) {
    if (!cls || [hooked containsObject:cls]) return;
    [hooked addObject:cls];
    SEL sel = @selector(presentDrawable:);
    Method m = class_getInstanceMethod(cls, sel);
    if (!m) return;
    typedef void (*Fn)(id, SEL, id);
    Fn orig = (Fn)method_getImplementation(m);
    IMP imp = imp_implementationWithBlock(^(id self, id drawable) {
        if ([drawable conformsToProtocol:@protocol(CAMetalDrawable)]) on_present(self, drawable);
        orig(self, sel, drawable);
    });
    class_replaceMethod(cls, sel, imp, method_getTypeEncoding(m));
    // The last command buffer the main thread committed: a frame presented in a transaction is read
    // back once it has finished (hook_drawable_present).
    SEL csel = @selector(commit);
    Method cm = class_getInstanceMethod(cls, csel);
    if (!cm) return;
    typedef void (*CFn)(id, SEL);
    CFn corig = (CFn)method_getImplementation(cm);
    class_replaceMethod(cls, csel, imp_implementationWithBlock(^(id self) {
        if ([NSThread isMainThread]) last_main_commit = self;
        corig(self, csel);
    }), method_getTypeEncoding(cm));
}

/// QPERF_ALLOCS: logs every texture and buffer of 1 MB or more the app makes on its Metal device,
/// with the caller's stack (`alloc`), to see what the graphics footprint is made of.
static void log_alloc(NSString *what, double mb) {
    if (mb < 1) return;
    NSArray *stack = [NSThread callStackSymbols];
    NSMutableArray *frames = [NSMutableArray array];
    for (NSUInteger i = 2; i < MIN(stack.count, 14); i++) {
        NSString *f = stack[i];
        NSRange r = [f rangeOfString:@"0x"]; NSString *sym = r.location == NSNotFound ? f : [f substringFromIndex:r.location];
        NSRange sp = [sym rangeOfString:@" "]; if (sp.location != NSNotFound) sym = [sym substringFromIndex:sp.location + 1];
        [frames addObject:sym];
    }
    emit([NSString stringWithFormat:@"qperf alloc t=%.2f mb=%.1f %@ stack=%@", now_rel(), mb, what, [frames componentsJoinedByString:@" | "]]);
}
/// QPERF_ALLOCS also logs every IOSurface made in the process, whoever makes it (window
/// backing stores, layers the system draws for views), by interposing IOSurfaceCreate.
#import <IOSurface/IOSurface.h>
static IOSurfaceRef qperf_IOSurfaceCreate(CFDictionaryRef props) {
    IOSurfaceRef s = IOSurfaceCreate(props);
    if (s && getenv("QPERF_ALLOCS"))
        log_alloc([NSString stringWithFormat:@"iosurface %zux%zu fmt=%x", IOSurfaceGetWidth(s), IOSurfaceGetHeight(s), (unsigned)IOSurfaceGetPixelFormat(s)],
                  IOSurfaceGetAllocSize(s) / 1048576.0);
    return s;
}
__attribute__((used, section("__DATA,__interpose"))) static struct { const void *replacement, *original; } qperf_interpose[] = {
    {(const void *)qperf_IOSurfaceCreate, (const void *)IOSurfaceCreate},
};

static void hook_device(id<MTLDevice> dev) {
    static BOOL done; if (done || !getenv("QPERF_ALLOCS")) return; done = YES;
    Class cls = [(NSObject *)dev class];
    { SEL sel = @selector(newTextureWithDescriptor:); Method m = class_getInstanceMethod(cls, sel);
      typedef id (*Fn)(id, SEL, MTLTextureDescriptor *); Fn orig = (Fn)method_getImplementation(m);
      method_setImplementation(m, imp_implementationWithBlock(^id(id self, MTLTextureDescriptor *d) {
          id t = orig(self, sel, d);
          if (d.storageMode != MTLStorageModeMemoryless)
              log_alloc([NSString stringWithFormat:@"texture %lux%lu fmt=%lu samples=%lu storage=%lu", (unsigned long)d.width, (unsigned long)d.height,
                         (unsigned long)d.pixelFormat, (unsigned long)d.sampleCount, (unsigned long)d.storageMode], [t allocatedSize] / 1048576.0);
          return t; })); }
    { SEL sel = @selector(newBufferWithLength:options:); Method m = class_getInstanceMethod(cls, sel);
      typedef id (*Fn)(id, SEL, NSUInteger, MTLResourceOptions); Fn orig = (Fn)method_getImplementation(m);
      method_setImplementation(m, imp_implementationWithBlock(^id(id self, NSUInteger len, MTLResourceOptions o) {
          id b = orig(self, sel, len, o);
          log_alloc([NSString stringWithFormat:@"buffer options=%lu", (unsigned long)o], len / 1048576.0);
          return b; })); }
    { SEL sel = @selector(newBufferWithBytes:length:options:); Method m = class_getInstanceMethod(cls, sel);
      typedef id (*Fn)(id, SEL, const void *, NSUInteger, MTLResourceOptions); Fn orig = (Fn)method_getImplementation(m);
      if (m) method_setImplementation(m, imp_implementationWithBlock(^id(id self, const void *p, NSUInteger len, MTLResourceOptions o) {
          log_alloc(@"buffer with bytes", len / 1048576.0);
          return orig(self, sel, p, len, o); })); }
    { SEL sel = @selector(newTextureWithDescriptor:iosurface:plane:); Method m = class_getInstanceMethod(cls, sel);
      typedef id (*Fn)(id, SEL, MTLTextureDescriptor *, IOSurfaceRef, NSUInteger); Fn orig = (Fn)method_getImplementation(m);
      if (m) method_setImplementation(m, imp_implementationWithBlock(^id(id self, MTLTextureDescriptor *d, IOSurfaceRef io, NSUInteger pl) {
          log_alloc([NSString stringWithFormat:@"iosurface texture %lux%lu", (unsigned long)d.width, (unsigned long)d.height], d.width * d.height * 4 / 1048576.0);
          return orig(self, sel, d, io, pl); })); }
    { SEL sel = @selector(newHeapWithDescriptor:); Method m = class_getInstanceMethod(cls, sel);
      typedef id (*Fn)(id, SEL, MTLHeapDescriptor *); Fn orig = (Fn)method_getImplementation(m);
      if (m) method_setImplementation(m, imp_implementationWithBlock(^id(id self, MTLHeapDescriptor *d) {
          log_alloc(@"heap", d.size / 1048576.0);
          return orig(self, sel, d); })); }
}

/// GPUI sets a layer's pixel format when it makes it: the moment to make its frames readable
/// and to hook the command buffer classes this device hands out.
static void hook_layer(void) {
    SEL sel = @selector(setPixelFormat:);
    Method m = class_getInstanceMethod([CAMetalLayer class], sel);
    typedef void (*Fn)(id, SEL, MTLPixelFormat);
    Fn orig = (Fn)method_getImplementation(m);
    method_setImplementation(m, imp_implementationWithBlock(^(CAMetalLayer *self, MTLPixelFormat f) {
        orig(self, sel, f);
        if (capture_max > 0) self.framebufferOnly = NO;
        id<MTLDevice> dev = self.device ?: MTLCreateSystemDefaultDevice();
        hook_device(dev);
        id<MTLCommandQueue> q = [dev newCommandQueue];
        hook_command_buffer([[q commandBuffer] class]);
        hook_command_buffer([[q commandBufferWithUnretainedReferences] class]);
    }));
}

/// QPERF_FRONT: a test window never shows in the middle of the user's screens. Its frame is
/// pinned, whatever the app asks for (placing, restoring, centring, resizing), to the outer edge:
/// the top right of the rightmost display, or the top left of the leftmost if it fits only there.
/// It floats over the windows there without the app being activated: a covered window's frames
/// never reach the display, and it takes no keys from the user. The harness (winguard) checks the
/// window server's own bounds and kills the app if a window is anywhere else.
static BOOL pinning;
static BOOL pinned_kind(NSWindow *w) { return pinning && (w.styleMask & NSWindowStyleMaskTitled) && ![w isKindOfClass:[NSPanel class]]; }
static NSRect slot(NSSize size) {
    NSScreen *right = nil, *left = nil;
    for (NSScreen *s in NSScreen.screens) {
        if (!right || NSMaxX(s.frame) > NSMaxX(right.frame)) right = s;
        if (!left || NSMinX(s.frame) < NSMinX(left.frame)) left = s;
    }
    // QPERF_PARK=sliver: as devtools parks scripted windows (src/devtools.rs, park_candidates):
    // past the leftmost display's left edge with 24 pt showing, centred vertically. Enough of it
    // is on screen that it is not occluded and keeps drawing.
    if (getenv("QPERF_PARK") && !strcmp(getenv("QPERF_PARK"), "sliver")) {
        NSRect f = left.frame;
        return NSMakeRect(NSMinX(f) - size.width + 24, NSMinY(f) + (f.size.height - size.height) / 2, size.width, size.height);
    }
    NSRect r = right.visibleFrame, l = left.visibleFrame;
    if (r.size.width >= size.width && r.size.height >= size.height)
        return NSMakeRect(NSMaxX(r) - size.width, NSMaxY(r) - size.height, size.width, size.height);
    if (l.size.width >= size.width && l.size.height >= size.height)
        return NSMakeRect(NSMinX(l), NSMaxY(l) - size.height, size.width, size.height);
    size.width = MIN(size.width, l.size.width); size.height = MIN(size.height, l.size.height);
    return NSMakeRect(NSMinX(l), NSMaxY(l) - size.height, size.width, size.height);
}

static void hook_frames(void) {
    Class W = [NSWindow class];
    { SEL sel = @selector(constrainFrameRect:toScreen:); Method m = class_getInstanceMethod(W, sel);
      typedef NSRect (*Fn)(id, SEL, NSRect, NSScreen *); Fn orig = (Fn)method_getImplementation(m);
      method_setImplementation(m, imp_implementationWithBlock(^NSRect(NSWindow *self, NSRect f, NSScreen *s) {
          return pinned_kind(self) ? slot(f.size) : orig(self, sel, f, s); })); }
    { SEL sel = @selector(setFrame:display:); Method m = class_getInstanceMethod(W, sel);
      typedef void (*Fn)(id, SEL, NSRect, BOOL); Fn orig = (Fn)method_getImplementation(m);
      method_setImplementation(m, imp_implementationWithBlock(^(NSWindow *self, NSRect f, BOOL d) {
          orig(self, sel, pinned_kind(self) ? slot(f.size) : f, d); })); }
    { SEL sel = @selector(setFrame:display:animate:); Method m = class_getInstanceMethod(W, sel);
      typedef void (*Fn)(id, SEL, NSRect, BOOL, BOOL); Fn orig = (Fn)method_getImplementation(m);
      method_setImplementation(m, imp_implementationWithBlock(^(NSWindow *self, NSRect f, BOOL d, BOOL a) {
          orig(self, sel, pinned_kind(self) ? slot(f.size) : f, d, NO); })); }
    { SEL sel = @selector(setFrameOrigin:); Method m = class_getInstanceMethod(W, sel);
      typedef void (*Fn)(id, SEL, NSPoint); Fn orig = (Fn)method_getImplementation(m);
      method_setImplementation(m, imp_implementationWithBlock(^(NSWindow *self, NSPoint p) {
          orig(self, sel, pinned_kind(self) ? slot(self.frame.size).origin : p); })); }
    { SEL sel = @selector(setFrameTopLeftPoint:); Method m = class_getInstanceMethod(W, sel);
      typedef void (*Fn)(id, SEL, NSPoint); Fn orig = (Fn)method_getImplementation(m);
      method_setImplementation(m, imp_implementationWithBlock(^(NSWindow *self, NSPoint p) {
          if (pinned_kind(self)) { NSRect s = slot(self.frame.size); p = NSMakePoint(s.origin.x, NSMaxY(s)); }
          orig(self, sel, p); })); }
    // No open or close animation: its scaled stand-in (0.9 to 1 of the size) is another window
    // to the window server, and further inside the screen edge than the window.
    { SEL sel = @selector(animationBehavior); Method m = class_getInstanceMethod(W, sel);
      typedef NSWindowAnimationBehavior (*Fn)(id, SEL); Fn orig = (Fn)method_getImplementation(m);
      method_setImplementation(m, imp_implementationWithBlock(^NSWindowAnimationBehavior(NSWindow *self) {
          return pinned_kind(self) ? NSWindowAnimationBehaviorNone : orig(self, sel); })); }
    { SEL sel = @selector(center); Method m = class_getInstanceMethod(W, sel);
      typedef void (*Fn)(id, SEL); Fn orig = (Fn)method_getImplementation(m);
      method_setImplementation(m, imp_implementationWithBlock(^(NSWindow *self) {
          if (pinned_kind(self)) [self setFrame:slot(self.frame.size) display:NO]; else orig(self, sel); })); }
}

static void hook_order(void) {
    SEL sel = @selector(orderWindow:relativeTo:);
    Method m = class_getInstanceMethod([NSWindow class], sel);
    typedef void (*Fn)(id, SEL, NSWindowOrderingMode, NSInteger);
    Fn orig = (Fn)method_getImplementation(m);
    static BOOL seen;
    method_setImplementation(m, imp_implementationWithBlock(^(NSWindow *self, NSWindowOrderingMode mode, NSInteger other) {
        if (mode != NSWindowOut && pinned_kind(self)) {
            [self setFrame:self.frame display:NO];  // pinned by the hook above
            self.level = NSFloatingWindowLevel;
        }
        orig(self, sel, mode, other);
        if (!seen && mode != NSWindowOut && self.frame.size.width > 300) {
            seen = YES;
            NSScreen *s = self.screen;
            // A window macOS counts as covered (behind the lock screen, say) is not drawn: no
            // frames to time. Logged at the start and on every change, for run.py to flag the run.
            NSWindow *w = self;
            void (^log)(void) = ^{ emit([NSString stringWithFormat:@"qperf occlusion t=%.2f visible=%d", now_rel(),
                                         (int)!!(w.occlusionState & NSWindowOcclusionStateVisible)]); };
            [NSNotificationCenter.defaultCenter addObserverForName:NSWindowDidChangeOcclusionStateNotification object:w queue:nil
                                                        usingBlock:^(NSNotification *n) { log(); }];
            dispatch_async(dispatch_get_main_queue(), log);
            emit([NSString stringWithFormat:@"qperf order t=%.2f w=%.0f h=%.0f x=%.0f y=%.0f scale=%.1f fps=%ld", now_rel(), self.frame.size.width,
                  self.frame.size.height, self.frame.origin.x, self.frame.origin.y, s.backingScaleFactor, (long)s.maximumFramesPerSecond]);
        }
    }));
}

// MARK: input probes

static double env_num(const char *k, double d) { const char *v = getenv(k); return v ? atof(v) : d; }

static void send_probe(NSString *kind, long i, double queued) {
    NSWindow *w = main_window();
    double ran = now_rel();
    if (!w) { emit([NSString stringWithFormat:@"qperf probe i=%ld kind=%@ nowindow=1 t=%.2f", i, kind, ran]); return; }
    NSRect f = w.frame;
    double fx = env_num("QPERF_PROBE_X", 0.6), fy = env_num("QPERF_PROBE_Y", 0.5);
    CGFloat top = NSMaxY(NSScreen.screens.firstObject.frame);
    if ([kind isEqualToString:@"keys"]) {
        // QPERF_PROBE_KEYS: keystrokes by turns, comma-separated, each a letter, `space` or
        // `delete`, after `cmd+` / `shift+` / `alt+` / `ctrl+` as wanted (`cmd+j,w,o,r,k`).
        NSArray<NSString *> *keys = [@(getenv("QPERF_PROBE_KEYS") ?: "x") componentsSeparatedByString:@","];
        NSString *spec = keys[i % keys.count];
        NSEventModifierFlags mods = 0;
        NSArray<NSString *> *parts = [spec componentsSeparatedByString:@"+"];
        for (NSString *m in [parts subarrayWithRange:NSMakeRange(0, parts.count - 1)]) {
            if ([m isEqualToString:@"cmd"]) mods |= NSEventModifierFlagCommand;
            else if ([m isEqualToString:@"shift"]) mods |= NSEventModifierFlagShift;
            else if ([m isEqualToString:@"alt"]) mods |= NSEventModifierFlagOption;
            else if ([m isEqualToString:@"ctrl"]) mods |= NSEventModifierFlagControl;
        }
        NSString *key = parts.lastObject, *chars = key;
        // ANSI key codes: GPUI reads both the characters and the code
        static NSDictionary<NSString *, NSNumber *> *codes;
        if (!codes) codes = @{@"a": @0, @"s": @1, @"d": @2, @"f": @3, @"h": @4, @"g": @5, @"z": @6, @"x": @7, @"c": @8, @"v": @9, @"b": @11, @"q": @12,
                              @"w": @13, @"e": @14, @"r": @15, @"y": @16, @"t": @17, @"o": @31, @"u": @32, @"i": @34, @"p": @35, @"l": @37, @"j": @38,
                              @"k": @40, @"n": @45, @"m": @46, @"space": @49, @"delete": @51};
        if ([key isEqualToString:@"space"]) chars = @" "; else if ([key isEqualToString:@"delete"]) chars = @"\x7f";
        NSPoint loc = NSMakePoint(f.size.width * fx, f.size.height * (1 - fy));
        for (NSNumber *t in @[@(NSEventTypeKeyDown), @(NSEventTypeKeyUp)]) {
            NSEvent *e = [NSEvent keyEventWithType:t.unsignedIntegerValue location:loc modifierFlags:mods timestamp:NSProcessInfo.processInfo.systemUptime
                                      windowNumber:w.windowNumber context:nil characters:chars charactersIgnoringModifiers:chars isARepeat:NO
                                           keyCode:(unsigned short)(codes[key] ?: @7).intValue];
            [w sendEvent:e];
        }
    } else if ([kind isEqualToString:@"type"]) {
        NSPoint loc = NSMakePoint(f.size.width * fx, f.size.height * (1 - fy));
        for (NSNumber *t in @[@(NSEventTypeKeyDown), @(NSEventTypeKeyUp)]) {
            NSEvent *e = [NSEvent keyEventWithType:t.unsignedIntegerValue location:loc modifierFlags:0 timestamp:NSProcessInfo.processInfo.systemUptime
                                      windowNumber:w.windowNumber context:nil characters:@"x" charactersIgnoringModifiers:@"x" isARepeat:NO keyCode:7];
            [w sendEvent:e];
        }
    } else if ([kind isEqualToString:@"drag"] || [kind isEqualToString:@"hover"]) {
        // drag: press at (X, Y), move QPERF_PROBE_DELTA pt a step (down for the first half of the
        // steps, back up for the second), let go on the last. QPERF_PROBE_XPT: X as points from the
        // window's right edge (a scrollbar). hover: the pointer to (X, Y) and (X2, Y2) by turns.
        long count = (long)env_num("QPERF_PROBE_COUNT", 10);
        double x = getenv("QPERF_PROBE_XPT") ? f.size.width - env_num("QPERF_PROBE_XPT", 4) : f.size.width * fx;
        double y = f.size.height * (1 - fy);
        NSEventType type = NSEventTypeMouseMoved;
        if ([kind isEqualToString:@"hover"]) {
            if (i % 2) { x = f.size.width * env_num("QPERF_PROBE_X2", fx); y = f.size.height * (1 - env_num("QPERF_PROBE_Y2", fy)); }
        } else {
            // the pointer onto the page, then onto the thumb (a frame to show it), then pressed
            static double at;
            double dy = env_num("QPERF_PROBE_DELTA", 4);
            long steps = count - 4;
            if (i == 0) { x = f.size.width / 2; y = f.size.height / 2; }
            else if (i == 1) at = y;
            else if (i == 2) type = NSEventTypeLeftMouseDown;
            else { at += i - 3 < steps / 2 ? -dy : dy; type = i == count - 1 ? NSEventTypeLeftMouseUp : NSEventTypeLeftMouseDragged; }
            if (i) y = at;
        }
        NSPoint loc = NSMakePoint(x, y);
        NSView *root = w.contentView, *view = [root hitTest:[root.superview convertPoint:loc fromView:nil]] ?: root;
        NSEvent *e = [NSEvent mouseEventWithType:type location:loc modifierFlags:0 timestamp:NSProcessInfo.processInfo.systemUptime
                                    windowNumber:w.windowNumber context:nil eventNumber:0 clickCount:type == NSEventTypeLeftMouseDown ? 1 : 0
                                        pressure:type == NSEventTypeLeftMouseUp || type == NSEventTypeMouseMoved ? 0 : 1];
        if (type == NSEventTypeLeftMouseDown) [view mouseDown:e];
        else if (type == NSEventTypeLeftMouseDragged) [view mouseDragged:e];
        else if (type == NSEventTypeLeftMouseUp) [view mouseUp:e];
        else [view mouseMoved:e];
    } else {
        // GPUI scrolls what is under the pointer as it last saw it: move it there first, as a
        // real pointer resting over the window would be.
        // Mouse events go straight to the view under the point, as devtools sends them:
        // -[NSWindow sendEvent:] drops them unless the window is key, and it must not take focus.
        NSPoint loc = NSMakePoint(f.size.width * fx, f.size.height * (1 - fy));
        NSView *root = w.contentView, *view = [root hitTest:[root.superview convertPoint:loc fromView:nil]] ?: root;
        [view mouseMoved:[NSEvent mouseEventWithType:NSEventTypeMouseMoved location:loc modifierFlags:0 timestamp:NSProcessInfo.processInfo.systemUptime
                                        windowNumber:w.windowNumber context:nil eventNumber:0 clickCount:0 pressure:0]];
        int32_t dy = (int32_t)env_num("QPERF_PROBE_DELTA", -40);
        if (getenv("QPERF_PROBE_ALTERNATE") && i % 2) dy = -dy;
        CGEventRef ce = CGEventCreateScrollWheelEvent2(NULL, kCGScrollEventUnitPixel, 1, dy, 0, 0);
        // An NSEvent made from a CGEvent has no window, and reports the CGEvent's location
        // (flipped) as its locationInWindow: give it the point in the window's coordinates.
        CGEventSetLocation(ce, CGPointMake(loc.x, top - loc.y));
        if (getenv("QPERF_PROBE_CONTINUOUS")) CGEventSetIntegerValueField(ce, kCGScrollWheelEventIsContinuous, 1);
        CGEventSetIntegerValueField(ce, kCGMouseEventWindowUnderMousePointer, w.windowNumber);
        CGEventSetIntegerValueField(ce, kCGMouseEventWindowUnderMousePointerThatCanHandleThisEvent, w.windowNumber);
        NSEvent *e = [NSEvent eventWithCGEvent:ce];
        CFRelease(ce);
        [view scrollWheel:e];
    }
    emit([NSString stringWithFormat:@"qperf probe i=%ld kind=%@ queued=%.2f t=%.2f done=%.2f", i, kind, queued, ran, now_rel()]);
}

/// Sends QPERF_PROBE_COUNT events every QPERF_PROBE_INTERVAL_MS, the first at
/// QPERF_PROBE_START_MS after exec. Each is queued on the main thread at its time.
static void start_probes(void) {
    const char *k = getenv("QPERF_PROBE");
    if (!k || !*k) return;
    NSString *kind = @(k);
    double at = env_num("QPERF_PROBE_START_MS", 2000), every = env_num("QPERF_PROBE_INTERVAL_MS", 200);
    long count = (long)env_num("QPERF_PROBE_COUNT", 10);
    // A real-time thread of its own: macOS coalesces the timers of an app that isn't in front (by
    // 100-200 ms here), and a probe must go out on time however the app is treated.
    [[[NSThread alloc] initWithBlock:^{
        thread_time_constraint_policy_data_t p = { .period = 0, .computation = (uint32_t)(0.0005 / tick_s),
                                                   .constraint = (uint32_t)(0.001 / tick_s), .preemptible = 1 };
        thread_policy_set(mach_thread_self(), THREAD_TIME_CONSTRAINT_POLICY, (thread_policy_t)&p, THREAD_TIME_CONSTRAINT_POLICY_COUNT);
        for (long i = 0; i < count; i++) {
            double due = at + i * every, wait = due - now_rel();
            if (wait > 0) mach_wait_until(mach_absolute_time() + (uint64_t)(wait / 1e3 / tick_s));
            double queued = now_rel();
            dispatch_async(dispatch_get_main_queue(), ^{ send_probe(kind, i, queued); });
        }
    }] start];
}

/// QPERF_CMD=<fifo>: window states for idle measurements (idle_compare.py), one word per line:
///   mini / unmini   miniaturize or restore every pinned window (no genie animation outside the edge)
///   hide / unhide   hide the app (Cmd-H) or show it again, without activating it
///   key             make the app believe it is frontmost and its window key (a caret blinks)
///                   without taking focus from the user: isActive / isKeyWindow answer YES and
///                   the became-active / became-key notifications are posted
///   unkey           undo `key`
/// The fifo is read through a dispatch source: it adds no timer or wakeup to the measured app.
static BOOL fake_key;
static void hook_key(void) {
    static BOOL done; if (done) return; done = YES;
    { SEL sel = @selector(isActive); Method m = class_getInstanceMethod([NSApplication class], sel);
      typedef BOOL (*Fn)(id, SEL); Fn orig = (Fn)method_getImplementation(m);
      method_setImplementation(m, imp_implementationWithBlock(^BOOL(id self) { return fake_key || orig(self, sel); })); }
    { SEL sel = @selector(isKeyWindow); Method m = class_getInstanceMethod([NSWindow class], sel);
      typedef BOOL (*Fn)(id, SEL); Fn orig = (Fn)method_getImplementation(m);
      method_setImplementation(m, imp_implementationWithBlock(^BOOL(NSWindow *self) { return (fake_key && self == main_window()) || orig(self, sel); })); }
    { SEL sel = @selector(keyWindow); Method m = class_getInstanceMethod([NSApplication class], sel);
      typedef id (*Fn)(id, SEL); Fn orig = (Fn)method_getImplementation(m);
      method_setImplementation(m, imp_implementationWithBlock(^id(id self) { return fake_key ? main_window() : orig(self, sel); })); }
}
/// With QPERF_FRONT the app never activates itself (an app launched while the user is idle may be
/// allowed to): it takes no focus from the user, and the `front` scene is the same every run.
static void hook_activation(void) {
    Class A = [NSApplication class];
    { SEL sel = @selector(activateIgnoringOtherApps:); Method m = class_getInstanceMethod(A, sel);
      if (m) method_setImplementation(m, imp_implementationWithBlock(^(id self, BOOL flag) { emit(@"qperf blocked activate"); })); }
    { SEL sel = NSSelectorFromString(@"activate"); Method m = class_getInstanceMethod(A, sel);
      if (m) method_setImplementation(m, imp_implementationWithBlock(^(id self) { emit(@"qperf blocked activate"); })); }
    Class R = [NSRunningApplication class];
    { SEL sel = @selector(activateWithOptions:); Method m = class_getInstanceMethod(R, sel);
      typedef BOOL (*Fn)(id, SEL, NSApplicationActivationOptions); Fn orig = (Fn)method_getImplementation(m);
      if (m) method_setImplementation(m, imp_implementationWithBlock(^BOOL(NSRunningApplication *self, NSApplicationActivationOptions o) {
          if (self.processIdentifier == getpid()) { emit(@"qperf blocked activate"); return NO; }
          return orig(self, sel, o); })); }
}

static void run_command(NSString *c) {
    emit([NSString stringWithFormat:@"qperf cmd %@ t=%.2f", c, now_rel()]);
    NSArray *ws = [NSApp.windows filteredArrayUsingPredicate:[NSPredicate predicateWithBlock:^BOOL(NSWindow *w, id _) { return pinned_kind(w); }]];
    if ([c isEqual:@"mini"]) for (NSWindow *w in ws) [w miniaturize:nil];
    else if ([c isEqual:@"unmini"]) for (NSWindow *w in ws) [w deminiaturize:nil];
    else if ([c isEqual:@"hide"]) [NSApp hide:nil];
    else if ([c isEqual:@"unhide"]) [NSApp unhideWithoutActivation];
    else if ([c isEqual:@"key"] || [c isEqual:@"unkey"]) {
        hook_key();
        fake_key = [c isEqual:@"key"];
        NSWindow *w = main_window();
        NSNotificationCenter *nc = NSNotificationCenter.defaultCenter;
        [nc postNotificationName:fake_key ? NSApplicationDidBecomeActiveNotification : NSApplicationDidResignActiveNotification object:NSApp];
        if (w) [nc postNotificationName:fake_key ? NSWindowDidBecomeKeyNotification : NSWindowDidResignKeyNotification object:w];
        if (w && fake_key) [w makeFirstResponder:w.firstResponder];
    }
}
static void start_commands(void) {
    const char *path = getenv("QPERF_CMD");
    if (!path) return;
    int fd = open(path, O_RDWR | O_NONBLOCK);  // RDWR: the fifo never reports EOF between writers
    if (fd < 0) return;
    static dispatch_source_t src;
    src = dispatch_source_create(DISPATCH_SOURCE_TYPE_READ, fd, 0, dispatch_get_main_queue());
    static NSMutableString *pending; pending = [NSMutableString string];
    dispatch_source_set_event_handler(src, ^{
        char buf[256]; ssize_t n;
        while ((n = read(fd, buf, sizeof buf)) > 0) [pending appendString:[[NSString alloc] initWithBytes:buf length:n encoding:NSUTF8StringEncoding]];
        NSRange r;
        while ((r = [pending rangeOfString:@"\n"]).location != NSNotFound) {
            NSString *line = [[pending substringToIndex:r.location] stringByTrimmingCharactersInSet:NSCharacterSet.whitespaceCharacterSet];
            [pending deleteCharactersInRange:NSMakeRange(0, r.location + 1)];
            if (line.length) run_command(line);
        }
    });
    dispatch_resume(src);
}

// QPERF_PROFILE=<ms>: the main thread's stack sampled every QPERF_PROFILE_US (default 1000) µs from
// exec for that long, written to $QPERF_PROFILE_OUT (profile.py reads it). `sample` attaches too late
// for start-up; this runs from the first instruction qperf gets. The thread is suspended, its frame
// pointers walked (arm64 macOS keeps them) and resumed: nothing is allocated while it is stopped.
enum { PMAX = 48, PNAMES = 128 };
typedef struct { double t; uint64_t tid; int n; uintptr_t pc[PMAX]; } psample;
static psample *psamples; static int pcount, pcap;
static mach_port_t main_mach; static uint64_t main_tid;
static struct { uint64_t tid; char name[64]; } pnames[PNAMES]; static int pnamed;
static uint64_t tid_of(mach_port_t t) {
    thread_identifier_info_data_t ii; mach_msg_type_number_t c = THREAD_IDENTIFIER_INFO_COUNT;
    return thread_info(t, THREAD_IDENTIFIER_INFO, (thread_info_t)&ii, &c) == KERN_SUCCESS ? ii.thread_id : 0;
}
static void remember_name(mach_port_t t, uint64_t tid) {
    for (int i = 0; i < pnamed; i++) if (pnames[i].tid == tid) { if (pnames[i].name[0]) return; goto set; }
    if (pnamed >= PNAMES) return;
    pnames[pnamed].tid = tid; pnames[pnamed].name[0] = 0; pnamed++;
    set:;
    thread_extended_info_data_t xi; mach_msg_type_number_t c = THREAD_EXTENDED_INFO_COUNT;
    if (thread_info(t, THREAD_EXTENDED_INFO, (thread_info_t)&xi, &c) == KERN_SUCCESS)
        for (int i = 0; i < pnamed; i++) if (pnames[i].tid == tid) { strlcpy(pnames[i].name, xi.pth_name, sizeof pnames[i].name); break; }
}
static void write_profile(const char *out) {
    FILE *f = fopen(out, "w"); if (!f) return;
    fprintf(f, "qperf-profile 2\n");
    for (uint32_t i = 0; i < _dyld_image_count(); i++) {
        const char *n = _dyld_get_image_name(i);
        if (strstr(n, "/quiet_md")) fprintf(f, "img %s 0x%lx\n", n, (uintptr_t)_dyld_get_image_header(i));
    }
    fprintf(f, "thread %llx main\n", main_tid);
    for (int i = 0; i < pnamed; i++) if (pnames[i].tid != main_tid) fprintf(f, "thread %llx %s\n", pnames[i].tid, pnames[i].name[0] ? pnames[i].name : "-");
    NSMutableSet *seen = [NSMutableSet set];
    for (int i = 0; i < pcount; i++) {
        fprintf(f, "s %.3f %llx", psamples[i].t, psamples[i].tid);
        for (int j = 0; j < psamples[i].n; j++) fprintf(f, " %lx", psamples[i].pc[j]);
        fprintf(f, "\n");
        for (int j = 0; j < psamples[i].n; j++) [seen addObject:@(psamples[i].pc[j])];
    }
    for (NSNumber *a in seen) {
        Dl_info di; uintptr_t pc = a.unsignedLongValue;
        if (dladdr((void *)pc, &di) && di.dli_fname) {
            const char *base = strrchr(di.dli_fname, '/'); base = base ? base + 1 : di.dli_fname;
            fprintf(f, "a %lx %s %s\n", pc, base, di.dli_sname && !strstr(di.dli_fname, "/quiet_md") ? di.dli_sname : "?");
        }
    }
    fclose(f);
}
// One thread's stack, read with vm_read_overwrite: a frame pointer that leads nowhere fails the read
// instead of faulting, so any thread can be walked while it is stopped.
static BOOL read_word(uintptr_t at, uintptr_t *v) {
    vm_size_t got = 0;
    return vm_read_overwrite(mach_task_self(), at, sizeof *v, (vm_address_t)v, &got) == KERN_SUCCESS && got == sizeof *v;
}
static void take(mach_port_t t, uint64_t tid) {
    if (pcount >= pcap || thread_suspend(t) != KERN_SUCCESS) return;
    psample *s = &psamples[pcount];
    arm_thread_state64_t st; mach_msg_type_number_t c = ARM_THREAD_STATE64_COUNT;
    if (thread_get_state(t, ARM_THREAD_STATE64, (thread_state_t)&st, &c) == KERN_SUCCESS) {
        s->t = now_rel(); s->tid = tid; s->n = 0;
        uintptr_t pc = arm_thread_state64_get_pc(st), lr = arm_thread_state64_get_lr(st), fp = arm_thread_state64_get_fp(st), sp = arm_thread_state64_get_sp(st);
        s->pc[s->n++] = pc;
        uintptr_t ret0 = 0;
        if (fp && !(fp & 7)) read_word(fp + 8, &ret0);
        if (lr && (lr & 0x0000000fffffffffULL) != (ret0 & 0x0000000fffffffffULL)) s->pc[s->n++] = lr & 0x0000000fffffffffULL;  // a leaf without a frame of its own
        while (s->n < PMAX && fp >= sp && !(fp & 7)) {
            uintptr_t ret, up;
            if (!read_word(fp + 8, &ret) || !read_word(fp, &up) || !ret) break;
            s->pc[s->n++] = ret & 0x0000000fffffffffULL;
            if (up <= fp) break;
            fp = up;
        }
        pcount++;
    }
    thread_resume(t);
}
static void *profiler(void *arg) {
    double until = ((double *)arg)[0], every = ((double *)arg)[1];
    BOOL all = getenv("QPERF_PROFILE_ALL") != NULL;
    thread_time_constraint_policy_data_t pol = { (uint32_t)(every / tick_s), (uint32_t)(every / 4 / tick_s), (uint32_t)(every / 2 / tick_s), 1 };
    thread_policy_set(mach_thread_self(), THREAD_TIME_CONSTRAINT_POLICY, (thread_policy_t)&pol, THREAD_TIME_CONSTRAINT_POLICY_COUNT);
    mach_port_t me = mach_thread_self();
    uint64_t next = mach_absolute_time();
    while (pcount < pcap && now_rel() < until) {
        if (!all) take(main_mach, main_tid);
        else {
            thread_act_array_t ts; mach_msg_type_number_t n;
            if (task_threads(mach_task_self(), &ts, &n) == KERN_SUCCESS) {
                for (mach_msg_type_number_t i = 0; i < n; i++) {
                    if (ts[i] != me) {
                        // a thread waiting in the kernel has nothing to say: only running ones are taken
                        thread_basic_info_data_t bi; mach_msg_type_number_t c = THREAD_BASIC_INFO_COUNT;
                        BOOL busy = thread_info(ts[i], THREAD_BASIC_INFO, (thread_info_t)&bi, &c) == KERN_SUCCESS && bi.run_state == TH_STATE_RUNNING;
                        uint64_t tid = tid_of(ts[i]);
                        if (ts[i] == main_mach || busy) { take(ts[i], tid); remember_name(ts[i], tid); }
                    }
                    mach_port_deallocate(mach_task_self(), ts[i]);
                }
                vm_deallocate(mach_task_self(), (vm_address_t)ts, n * sizeof(thread_t));
            }
        }
        next += (uint64_t)(every / tick_s);
        mach_wait_until(next);
    }
    write_profile(getenv("QPERF_PROFILE_OUT"));
    emit([NSString stringWithFormat:@"qperf profile samples=%d t=%.2f", pcount, now_rel()]);
    return NULL;
}
static void start_profiler(void) {
    const char *ms = getenv("QPERF_PROFILE");
    if (!ms || !getenv("QPERF_PROFILE_OUT")) return;
    static double arg[2]; arg[0] = atof(ms); arg[1] = env_num("QPERF_PROFILE_US", 1000) / 1e6;
    pcap = ((int)(arg[0] / (arg[1] * 1e3)) + 16) * (getenv("QPERF_PROFILE_ALL") ? 6 : 1);
    psamples = calloc(pcap, sizeof(psample));
    main_mach = mach_thread_self(); main_tid = tid_of(main_mach);
    pthread_t t; pthread_create(&t, NULL, profiler, arg); pthread_detach(t);
}

__attribute__((constructor)) static void qperf_init(void) {
    const char *path = getenv("QPERF_LOG");
    if (!path) return;
    mach_timebase_info_data_t tb; mach_timebase_info(&tb);
    tick_s = (double)tb.numer / tb.denom / 1e9;
    mach_to_epoch = epoch_now() - mach_s();
    struct kinfo_proc kp; size_t len = sizeof kp; int mib[4] = {CTL_KERN, KERN_PROC, KERN_PROC_PID, getpid()};
    sysctl(mib, 4, &kp, &len, NULL, 0);
    start_epoch = kp.kp_proc.p_starttime.tv_sec + kp.kp_proc.p_starttime.tv_usec / 1e6;
    logfd = open(path, O_WRONLY | O_CREAT | O_APPEND, 0644);
    // The library is loaded into children too (the CLI, a relaunch): only the first process logs.
    unsetenv("DYLD_INSERT_LIBRARIES");
    capture_max = (int)env_num("QPERF_CAPTURE", 0);
    scale = (int)env_num("QPERF_SCALE", 4);
    if (getenv("QPERF_DIR")) dir = @(getenv("QPERF_DIR"));
    if (!dir) capture_max = 0;
    writer = dispatch_queue_create("qperf.writer", DISPATCH_QUEUE_SERIAL);
    hooked = [NSMutableSet set];
    emit([NSString stringWithFormat:@"qperf start epoch=%.6f pid=%d load=%.2f", start_epoch, getpid(), now_rel()]);
    start_profiler();
    // QPERF_FRAMES=0: no frame hooks (idle_compare.py's CPU numbers: other apps draw in processes
    // nothing is injected into, so the measured app carries none of qperf's per-frame work either).
    BOOL frame_hooks = env_num("QPERF_FRAMES", 1) != 0;
    if (frame_hooks) { hook_layer(); hook_drawable_present(); }
    pinning = getenv("QPERF_FRONT") != NULL;
    if (pinning) { hook_frames(); hook_activation(); }
    hook_order();
    if (frame_hooks) { hook_display_link(); hook_ticks(); watch_main_wakes(); }
    start_probes();
    // NSApp exists only once the app has started; commands arrive long after that.
    dispatch_async(dispatch_get_main_queue(), ^{ start_commands(); });
}
