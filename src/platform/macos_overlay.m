#import <AppKit/AppKit.h>
#import <CoreAudio/CoreAudio.h>
#import <CoreGraphics/CoreGraphics.h>
#import <Foundation/Foundation.h>
#import <Network/Network.h>
#include <stdbool.h>

// AppKit state is confined to the main thread, including display reconfiguration.
static NSMutableArray<NSWindow *> *overlays;
static BOOL isCovered;
static id screenObserver;

@interface BlackoutWindow : NSWindow
@end

@implementation BlackoutWindow
- (NSRect)constrainFrameRect:(NSRect)frameRect toScreen:(NSScreen *)screen {
    (void)screen;
    return frameRect;
}

- (BOOL)canBecomeKeyWindow {
    return NO;
}
@end

static void clearOverlays(void) {
    for (NSWindow *window in overlays) {
        [window orderOut:nil];
        [window close];
    }
    [overlays removeAllObjects];
}

static BOOL applyCover(BOOL covered) {
    @try {
        clearOverlays();
        if (!covered) {
            return YES;
        }
        for (NSScreen *screen in [NSScreen screens]) {
            // The frame is already in global screen coordinates.
            NSWindow *window = [[BlackoutWindow alloc] initWithContentRect:screen.frame
                                                                 styleMask:NSWindowStyleMaskBorderless
                                                                   backing:NSBackingStoreBuffered
                                                                     defer:NO];
            if (!window) {
                clearOverlays();
                return NO;
            }
            window.releasedWhenClosed = NO;
            [overlays addObject:window];
            window.backgroundColor = [NSColor blackColor];
            window.opaque = YES;
            window.hasShadow = NO;
            window.ignoresMouseEvents = NO;
            window.level = CGShieldingWindowLevel();
            window.collectionBehavior = NSWindowCollectionBehaviorCanJoinAllSpaces |
                                        NSWindowCollectionBehaviorFullScreenAuxiliary |
                                        NSWindowCollectionBehaviorStationary |
                                        NSWindowCollectionBehaviorIgnoresCycle;
            [window setFrame:screen.frame display:YES];
            [window orderFrontRegardless];
            if (![window isVisible]) {
                clearOverlays();
                return NO;
            }
        }
        return YES;
    } @catch (NSException *exception) {
        NSLog(@"暗転用ウインドウの更新に失敗しました（%@）", exception.name);
        clearOverlays();
        return NO;
    }
}

bool macos_overlay_set_covered(bool covered) {
    __block BOOL success = NO;
    void (^update)(void) = ^{
        success = applyCover(covered);
        if (success) {
            isCovered = covered;
        }
    };
    if ([NSThread isMainThread]) {
        update();
    } else {
        dispatch_sync(dispatch_get_main_queue(), update);
    }
    return success;
}

bool macos_app_init(void) {
    @autoreleasepool {
        [NSApplication sharedApplication];
        if (![NSApp setActivationPolicy:NSApplicationActivationPolicyAccessory]) {
            return false;
        }
        [NSApp finishLaunching];
        overlays = [NSMutableArray array];
        screenObserver = [[NSNotificationCenter defaultCenter]
            addObserverForName:NSApplicationDidChangeScreenParametersNotification
                        object:nil
                         queue:[NSOperationQueue mainQueue]
                    usingBlock:^(NSNotification *notification) {
            (void)notification;
            if (isCovered && !applyCover(YES)) {
                NSLog(@"ディスプレイ変更後の再暗転に失敗しました");
            }
        }];
        return true;
    }
}

void macos_app_run(void) {
    @autoreleasepool {
        [NSApp run];
        [[NSNotificationCenter defaultCenter] removeObserver:screenObserver];
        screenObserver = nil;
        clearOverlays();
    }
}

void macos_app_stop(void) {
    dispatch_async(dispatch_get_main_queue(), ^{
        [NSApp stop:nil];
        // Wake nextEventMatchingMask so the run loop observes stop immediately.
        NSEvent *event = [NSEvent otherEventWithType:NSEventTypeApplicationDefined
                                            location:NSZeroPoint
                                       modifierFlags:0
                                           timestamp:0
                                        windowNumber:0
                                             context:nil
                                             subtype:0
                                               data1:0
                                               data2:0];
        [NSApp postEvent:event atStart:YES];
    });
}

enum { AudioUnsupported = 1 };
static const AudioObjectPropertyElement AudioMainElement = 0;

typedef struct {
    AudioDeviceID device;
    AudioObjectPropertyAddress addresses[2];
    UInt32 values[2];
    unsigned count;
} MuteControls;

static OSStatus readMuteControls(MuteControls *controls) {
    AudioObjectPropertyAddress output = {
        kAudioHardwarePropertyDefaultOutputDevice,
        kAudioObjectPropertyScopeGlobal,
        AudioMainElement
    };
    UInt32 size = sizeof(controls->device);
    OSStatus status = AudioObjectGetPropertyData(kAudioObjectSystemObject, &output,
                                                0, NULL, &size, &controls->device);
    if (status != noErr) {
        return status;
    }
    if (controls->device == kAudioObjectUnknown) {
        return AudioUnsupported;
    }

    for (UInt32 element = AudioMainElement; element <= 2; ++element) {
        AudioObjectPropertyAddress address = {
            kAudioDevicePropertyMute, kAudioObjectPropertyScopeOutput, element
        };
        if (!AudioObjectHasProperty(controls->device, &address)) {
            continue;
        }
        Boolean writable = false;
        status = AudioObjectIsPropertySettable(controls->device, &address, &writable);
        if (status != noErr) {
            return status;
        }
        if (!writable) {
            continue;
        }
        unsigned index = controls->count;
        size = sizeof(UInt32);
        status = AudioObjectGetPropertyData(controls->device, &address, 0, NULL,
                                            &size, &controls->values[index]);
        if (status != noErr) {
            return status;
        }
        controls->addresses[index] = address;
        controls->count++;
        if (element == AudioMainElement) {
            break;
        }
    }
    return controls->count ? noErr : AudioUnsupported;
}

int32_t macos_audio_get_muted(bool *muted) {
    MuteControls controls = {0};
    OSStatus status = readMuteControls(&controls);
    if (status != noErr) {
        return status;
    }
    *muted = controls.values[0] != 0;
    // A single persisted flag cannot restore an asymmetric stereo mute.
    if (controls.count == 2 && *muted != (controls.values[1] != 0)) {
        return AudioUnsupported;
    }
    return noErr;
}

int32_t macos_audio_set_muted(bool muted) {
    MuteControls controls = {0};
    OSStatus status = readMuteControls(&controls);
    if (status != noErr) {
        return status;
    }
    UInt32 value = muted ? 1 : 0;
    for (unsigned i = 0; i < controls.count; ++i) {
        status = AudioObjectSetPropertyData(controls.device, &controls.addresses[i],
                                            0, NULL, sizeof(value), &value);
        if (status != noErr) {
            if (i > 0) {
                OSStatus rollback = AudioObjectSetPropertyData(controls.device, &controls.addresses[0],
                                                               0, NULL, sizeof(UInt32), &controls.values[0]);
                if (rollback != noErr) {
                    NSLog(@"音声チャンネルの復元に失敗しました（%d）", (int)rollback);
                }
            }
            return status;
        }
    }
    return noErr;
}

// Network.framework supplies TLS and system certificate verification for wss.
typedef void (*Completion)(void *, const uint8_t *, size_t, bool);

@interface MacLinkTLS : NSObject
@property(nonatomic, strong) nw_connection_t connection;
@property(nonatomic, strong) dispatch_queue_t queue;
@property(nonatomic) void *context;
@property(nonatomic) Completion onOpen;
@property(nonatomic, readonly) bool cancelled;
- (void)finishOpen:(bool)failed;
@end

@implementation MacLinkTLS
// Only the connection's serial queue can cancel or consume the open callback.
- (void)finishOpen:(bool)failed {
    if (failed && !_cancelled) {
        _cancelled = true;
        nw_connection_cancel(_connection);
    }
    if (_onOpen) {
        Completion done = _onOpen;
        _onOpen = NULL;
        done(_context, NULL, 0, failed);
        _context = NULL;
    }
}
@end

void *macos_tls_open(const char *host, const char *port, void *context, Completion done) {
    @autoreleasepool {
        nw_endpoint_t endpoint = nw_endpoint_create_host(host, port);
        nw_parameters_t params = nw_parameters_create_secure_tcp(
            NW_PARAMETERS_DEFAULT_CONFIGURATION, NW_PARAMETERS_DEFAULT_CONFIGURATION);
        nw_connection_t connection = nw_connection_create(endpoint, params);
        if (!connection) {
            done(context, NULL, 0, true);
            return NULL;
        }
        MacLinkTLS *tls = [MacLinkTLS new];
        tls.connection = connection;
        tls.queue = dispatch_queue_create("local.macos-link.tls", DISPATCH_QUEUE_SERIAL);
        tls.context = context;
        tls.onOpen = done;
        nw_connection_set_queue(connection, tls.queue);
        __weak MacLinkTLS *weakTLS = tls;
        nw_connection_set_state_changed_handler(connection, ^(nw_connection_state_t state, nw_error_t error) {
            (void)error;
            if (state == nw_connection_state_ready) {
                [weakTLS finishOpen:false];
            } else if (state == nw_connection_state_waiting ||
                       state == nw_connection_state_failed ||
                       state == nw_connection_state_cancelled) {
                [weakTLS finishOpen:true];
            }
        });
        nw_connection_start(connection);
        return (__bridge_retained void *)tls;
    }
}

void macos_tls_close(void *raw) {
    MacLinkTLS *tls = (__bridge_transfer MacLinkTLS *)raw;
    dispatch_async(tls.queue, ^{
        [tls finishOpen:true];
    });
}

void macos_tls_read(void *raw, void *context, Completion done) {
    MacLinkTLS *tls = (__bridge MacLinkTLS *)raw;
    dispatch_async(tls.queue, ^{
        if (tls.cancelled) {
            done(context, NULL, 0, true);
            return;
        }
        nw_connection_receive(tls.connection, 1, 16384,
            ^(dispatch_data_t data, nw_content_context_t content, bool complete, nw_error_t error) {
            (void)content;
            (void)complete;
            if (!data || error) {
                done(context, NULL, 0, error != NULL);
                return;
            }
            const void *bytes = NULL;
            size_t length = 0;
            __attribute__((objc_precise_lifetime)) dispatch_data_t mapped =
                dispatch_data_create_map(data, &bytes, &length);
            done(context, bytes, length, mapped == NULL);
        });
    });
}

void macos_tls_write(void *raw, const uint8_t *bytes, size_t length, void *context, Completion done) {
    MacLinkTLS *tls = (__bridge MacLinkTLS *)raw;
    // The default destructor makes dispatch_data_create copy the input buffer.
    dispatch_data_t data = dispatch_data_create(bytes, length, NULL, DISPATCH_DATA_DESTRUCTOR_DEFAULT);
    dispatch_async(tls.queue, ^{
        if (tls.cancelled) {
            done(context, NULL, 0, true);
            return;
        }
        nw_connection_send(tls.connection, data, NW_CONNECTION_DEFAULT_MESSAGE_CONTEXT,
                           true, ^(nw_error_t error) {
            done(context, NULL, 0, error != NULL);
        });
    });
}
