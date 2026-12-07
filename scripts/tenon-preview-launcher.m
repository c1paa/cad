#import <AppKit/AppKit.h>
#import <Security/Security.h>

static NSString *const previewID = @"org.tenon.cad.preview";

static int fail(NSString *reason) {
    fprintf(stderr, "%s\n", reason.UTF8String);
    if (!getenv("TENON_PREVIEW_TEST_NO_ALERT")) {
        [NSApplication sharedApplication];
        [NSApp setActivationPolicy:NSApplicationActivationPolicyAccessory];
        NSAlert *alert = [[NSAlert alloc] init];
        alert.messageText = @"Tenon Preview";
        alert.informativeText = reason;
        [alert runModal];
    }
    return 1;
}

int main(void) {
    @autoreleasepool {
        NSString *root = [NSBundle.mainBundle objectForInfoDictionaryKey:@"TenonPreviewRoot"];
        if (![root isKindOfClass:NSString.class] || ![root hasPrefix:@"/"]) return fail(@"The preview launcher has no local release directory.");
        for (NSRunningApplication *app in [NSRunningApplication runningApplicationsWithBundleIdentifier:previewID]) {
            if (!app.terminated) {
                [app activateWithOptions:0];
                return 0;
            }
        }
        NSURL *releases = [NSURL fileURLWithPath:[root stringByAppendingPathComponent:@"releases"]].URLByResolvingSymlinksInPath;
        NSURL *app = [NSURL fileURLWithPath:[root stringByAppendingPathComponent:@"current/Tenon Preview.app"]].URLByResolvingSymlinksInPath;
        if (![app.path hasPrefix:[releases.path stringByAppendingString:@"/"]]) return fail(@"No verified preview has been published locally.");
        NSBundle *bundle = [NSBundle bundleWithURL:app];
        SecStaticCodeRef code = NULL;
        OSStatus status = SecStaticCodeCreateWithPath((__bridge CFURLRef)app, kSecCSDefaultFlags, &code);
        if (status == errSecSuccess) {
            status = SecStaticCodeCheckValidity(code, kSecCSStrictValidate | kSecCSCheckNestedCode, NULL);
            CFRelease(code);
        }
        if (status != errSecSuccess || ![bundle.bundleIdentifier isEqualToString:previewID]) {
            return fail(@"The current preview bundle is missing or could not be verified. Publish a verified local copy again.");
        }
        NSWorkspaceOpenConfiguration *config = [NSWorkspaceOpenConfiguration configuration];
        config.activates = YES;
        config.createsNewApplicationInstance = NO;
        config.environment = @{@"TENON_HOME": [root stringByAppendingPathComponent:@"data"]};
        __block BOOL done = NO;
        __block NSError *launchError = nil;
        [[NSWorkspace sharedWorkspace] openApplicationAtURL:app configuration:config completionHandler:^(NSRunningApplication *running, NSError *error) {
            dispatch_async(dispatch_get_main_queue(), ^{
                launchError = error;
                done = YES;
            });
        }];
        NSDate *deadline = [NSDate dateWithTimeIntervalSinceNow:20];
        while (!done && [deadline timeIntervalSinceNow] > 0) {
            [[NSRunLoop mainRunLoop] runUntilDate:[NSDate dateWithTimeIntervalSinceNow:.05]];
        }
        if (!done) return fail(@"macOS did not finish opening the preview.");
        if (launchError) return fail(launchError.localizedDescription);
        return 0;
    }
}
