#import <Foundation/Foundation.h>
#import <LocalAuthentication/LocalAuthentication.h>
#import <dispatch/dispatch.h>

// Called only on a worker. Each request gets a fresh context, with no PIN fallback.
int filepika_touch_id(int enroll) {
    @autoreleasepool {
        LAContext *context = [LAContext new];
        context.localizedFallbackTitle = @"";
        context.touchIDAuthenticationAllowableReuseDuration = 0;
        LAPolicy policy = LAPolicyDeviceOwnerAuthenticationWithBiometrics;
        if (![context canEvaluatePolicy:policy error:NULL] || context.biometryType != LABiometryTypeTouchID) {
            return -1;
        }
        NSString *reason = enroll ? @"Enable quick unlock for this FilePika vault" : @"Unlock this FilePika vault";
        dispatch_semaphore_t done = dispatch_semaphore_create(0);
        __block BOOL verified = NO;
        [context evaluatePolicy:policy localizedReason:reason reply:^(BOOL ok, NSError *error) {
            verified = ok;
            dispatch_semaphore_signal(done);
        }];
        long timeout = dispatch_semaphore_wait(done, dispatch_time(DISPATCH_TIME_NOW, 90 * NSEC_PER_SEC));
        [context invalidate];
        return timeout == 0 && verified ? 1 : 0;
    }
}
