// appwatch <pid> <seconds>: times any app's launch from outside it, with nothing injected (other.py,
// for apps with the hardened runtime, which refuse qperf). Prints, in epoch seconds:
//   start <t>            the process's exec, from the kernel (proc_pidinfo)
//   window <t> <x y w h> the window server first lists an on-screen window of it wider than 500 pt
//   drawn <t>            the first capture of that window that isn't one flat colour
//   settled <t> <n>      the first capture from which every later one looks like the last (under
//                        0.3% of a 96 x 60 grid of samples differ by more than 32 levels); n captures
// Captures go on every 8 ms or so for <seconds> after the window shows; each is timed when it
// returned. Needs the screen-recording permission for the window's pixels (the window server
// returns the bare frame without it: drawn and settled are then the window's own shown time).
// Keeps no picture: only the grid.
#import <Cocoa/Cocoa.h>
#import <dlfcn.h>
#import <libproc.h>
#import <sys/time.h>
static double now(void) { struct timeval tv; gettimeofday(&tv, NULL); return tv.tv_sec + tv.tv_usec / 1e6; }
enum { GW = 96, GH = 60, N = GW * GH };
typedef CGImageRef (*CreateImage)(CGRect, CGWindowListOption, CGWindowID, CGWindowImageOption);
static BOOL grid(CreateImage create, CGWindowID wid, uint8_t *out) {
    CGImageRef img = create(CGRectNull, kCGWindowListOptionIncludingWindow, wid, kCGWindowImageBoundsIgnoreFraming | kCGWindowImageNominalResolution);
    if (!img) return NO;
    uint8_t *px = calloc(N, 4);
    CGColorSpaceRef cs = CGColorSpaceCreateDeviceRGB();
    CGContextRef ctx = CGBitmapContextCreate(px, GW, GH, 8, GW * 4, cs, (CGBitmapInfo)kCGImageAlphaNoneSkipLast);
    CGContextSetInterpolationQuality(ctx, kCGInterpolationLow);
    CGContextDrawImage(ctx, CGRectMake(0, 0, GW, GH), img);
    for (int i = 0; i < N; i++) out[i] = (px[i * 4] * 30 + px[i * 4 + 1] * 59 + px[i * 4 + 2] * 11) / 100;
    CGContextRelease(ctx); CGColorSpaceRelease(cs); CGImageRelease(img); free(px);
    return YES;
}
static int differ(const uint8_t *a, const uint8_t *b) { int n = 0; for (int i = 0; i < N; i++) n += abs(a[i] - b[i]) > 32; return n; }
int main(int argc, char **argv) {
    @autoreleasepool {
        if (argc < 3) return 2;
        int pid = atoi(argv[1]);
        double seconds = atof(argv[2]), end = now() + seconds + 30;
        CreateImage create = (CreateImage)dlsym(RTLD_DEFAULT, "CGWindowListCreateImage");
        struct proc_bsdinfo bi;
        if (proc_pidinfo(pid, PROC_PIDTBSDINFO, 0, &bi, sizeof bi) == sizeof bi)
            printf("start %.6f\n", bi.pbi_start_tvsec + bi.pbi_start_tvusec / 1e6);
        fflush(stdout);
        CGWindowID wid = 0;
        while (!wid && now() < end && kill(pid, 0) == 0) {
            NSArray *rows = CFBridgingRelease(CGWindowListCopyWindowInfo(kCGWindowListOptionOnScreenOnly, kCGNullWindowID));
            double t = now();
            for (NSDictionary *row in rows) {
                if ([row[(id)kCGWindowOwnerPID] intValue] != pid || [row[(id)kCGWindowLayer] intValue] != 0) continue;
                CGRect w; CGRectMakeWithDictionaryRepresentation((__bridge CFDictionaryRef)row[(id)kCGWindowBounds], &w);
                if (w.size.width <= 500) continue;
                wid = [row[(id)kCGWindowNumber] unsignedIntValue];
                printf("window %.6f %.0f %.0f %.0f %.0f\n", t, w.origin.x, w.origin.y, w.size.width, w.size.height);
                fflush(stdout);
                break;
            }
            if (!wid) usleep(2000);
        }
        if (!wid || !create) return 0;
        int cap = 4096, n = 0;
        uint8_t *shots = malloc((size_t)cap * N); double *at = malloc(cap * sizeof(double));
        double stop = now() + seconds;
        while (now() < stop && n < cap && kill(pid, 0) == 0) {
            if (grid(create, wid, shots + (size_t)n * N)) { at[n] = now(); n++; }
            usleep(8000);
        }
        if (!n) return 0;
        for (int i = 0; i < n; i++) {
            const uint8_t *g = shots + (size_t)i * N; int lo = 255, hi = 0;
            for (int j = 0; j < N; j++) { if (g[j] < lo) lo = g[j]; if (g[j] > hi) hi = g[j]; }
            if (hi - lo > 32) { printf("drawn %.6f\n", at[i]); break; }
        }
        const uint8_t *last = shots + (size_t)(n - 1) * N;
        int settled = 0;
        for (int i = n - 1; i >= 0; i--) if (differ(shots + (size_t)i * N, last) > N * 3 / 1000) { settled = i + 1; break; }
        printf("settled %.6f %d\n", at[settled], n);
        fflush(stdout);
    }
    return 0;
}
