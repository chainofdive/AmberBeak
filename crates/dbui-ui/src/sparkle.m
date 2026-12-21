// Linked only into the signed macOS distribution. Sparkle owns the
// download, verification, swap and relaunch. GPUI owns the main window.
#import <AppKit/AppKit.h>
#import <Sparkle/Sparkle.h>
#include <stdbool.h>

typedef const char *(*RestartBlocker)(void);

@interface AmberBeakUpdaterDelegate : NSObject <SPUUpdaterDelegate>
@property (nonatomic) RestartBlocker restartBlocker;
@end

@implementation AmberBeakUpdaterDelegate
- (BOOL)updaterShouldRelaunchApplication:(SPUUpdater *)updater {
    const char *reason = self.restartBlocker();
    if (reason == NULL) return YES;

    // Abort this attempt. Never keep a delayed relaunch queued behind an
    // edit or a query. Present the explanation after Sparkle closes its UI.
    NSString *message = [NSString stringWithUTF8String:reason];
    dispatch_async(dispatch_get_main_queue(), ^{
        NSAlert *alert = [[NSAlert alloc] init];
        alert.messageText = @"Update postponed";
        alert.informativeText = [message stringByAppendingString:
            @" Then choose AmberBeak → Check for Updates… to try again."];
        [alert addButtonWithTitle:@"OK"];
        [alert runModal];
    });
    return NO;
}
@end

// The controller only holds a weak reference to its delegate.
static AmberBeakUpdaterDelegate *delegate;
static SPUStandardUpdaterController *controller;

void amberbeak_start_updater(RestartBlocker blocker) {
    delegate = [[AmberBeakUpdaterDelegate alloc] init];
    delegate.restartBlocker = blocker;
    controller = [[SPUStandardUpdaterController alloc] initWithUpdaterDelegate:delegate
                                                           userDriverDelegate:nil];
}

void amberbeak_check_for_updates(void) {
    // Leave GPUI's action dispatch before entering AppKit's event loop.
    dispatch_async(dispatch_get_main_queue(), ^{
        if (controller.updater.canCheckForUpdates) {
            [controller checkForUpdates:nil];
        }
    });
}

bool amberbeak_automatic_checks(void) {
    return controller.updater.automaticallyChecksForUpdates;
}

void amberbeak_set_automatic_checks(bool enabled) {
    if (enabled != amberbeak_automatic_checks()) {
        controller.updater.automaticallyChecksForUpdates = enabled;
    }
}
