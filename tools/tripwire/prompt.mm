#import <AppKit/AppKit.h>
#import <Security/Security.h>
#include <atomic>
#include <cstdio>
#include <cstring>
#include <set>
#include <string>
#include <thread>
#include <unistd.h>

static std::atomic<int> clicks{0};
static std::atomic<bool> asking{false};
static double Now() { return CFAbsoluteTimeGetCurrent(); }

@interface Pad : NSView
@end
@implementation Pad
- (BOOL)acceptsFirstMouse:(NSEvent*)event { return YES; }
- (void)mouseDown:(NSEvent*)event { ++clicks; }
@end

static bool Ask() {
  const char* right = "dev.ardia.prompt-proof.access-passwords";
  AuthorizationRef authorization = nullptr;
  OSStatus status = AuthorizationCreate(nullptr, kAuthorizationEmptyEnvironment, kAuthorizationFlagDefaults, &authorization);
  printf("AuthorizationCreate %d\n", (int)status);
  CFDictionaryRef known = nullptr;
  OSStatus found = AuthorizationRightGet(right, &known);
  if (known) CFRelease(known);
  printf("AuthorizationRightGet %d, on the main thread %d\n", (int)found, NSThread.isMainThread);
  if (found != errAuthorizationSuccess) status = AuthorizationRightSet(authorization, right, CFSTR(kAuthorizationRuleAuthenticateAsSessionUser), nullptr, nullptr, nullptr);
  if (found != errAuthorizationSuccess) printf("AuthorizationRightSet %d\n", (int)status);
  if (status != errAuthorizationSuccess) return false;
  AuthorizationItem item = {right, 0, nullptr, 0};
  AuthorizationRights rights = {1, &item};
  char words[] = "The test is trying to show a password prompt.";
  AuthorizationItem prompt = {kAuthorizationEnvironmentPrompt, strlen(words), words, 0};
  AuthorizationEnvironment environment = {1, &prompt};
  printf("asking with AuthorizationCopyRights\n");
  asking = true;
  status = AuthorizationCopyRights(authorization, &rights, &environment,
                                   kAuthorizationFlagInteractionAllowed | kAuthorizationFlagExtendRights | kAuthorizationFlagPreAuthorize | kAuthorizationFlagDestroyRights, nullptr);
  printf("AuthorizationCopyRights returned %d\n", (int)status);
  return status == errAuthorizationSuccess;
}

static std::multiset<std::string> Prompts() {
  std::multiset<std::string> found;
  NSArray* windows = CFBridgingRelease(CGWindowListCopyWindowInfo(kCGWindowListOptionOnScreenOnly, kCGNullWindowID));
  for (NSDictionary* window in windows) {
    NSString* owner = window[(id)kCGWindowOwnerName];
    if ([owner isEqual:@"SecurityAgent"] || [owner isEqual:@"coreautha"] || [owner isEqual:@"coreauthd"] || [owner isEqual:@"LocalAuthenticationRemoteService"]) found.insert(owner.UTF8String);
  }
  return found;
}

int main(int argc, char** argv) {
  setvbuf(stdout, nullptr, _IOLBF, 0);
  @autoreleasepool {
    if (!strcmp(argv[1], "look")) {
      for (auto& owner : Prompts()) printf("%s\n", owner.c_str());
      return 0;
    }
    bool worker = !strcmp(argv[1], "worker");
    int seconds = atoi(argv[2]);
    [NSApplication sharedApplication];
    NSApp.activationPolicy = NSApplicationActivationPolicyRegular;
    NSWindow* window = [[NSWindow alloc] initWithContentRect:NSMakeRect(80, 80, 320, 200) styleMask:NSWindowStyleMaskTitled backing:NSBackingStoreBuffered defer:NO];
    window.contentView = [Pad new];
    [window orderFrontRegardless];
    NSInteger number = window.windowNumber;
    static std::atomic<bool> asked{false}, answered{false};
    static std::atomic<double> turn{0}, longest{0};
    CFRunLoopObserverRef observer = CFRunLoopObserverCreateWithHandler(nullptr, kCFRunLoopAllActivities, true, 0, ^(CFRunLoopObserverRef, CFRunLoopActivity) { turn = Now(); });
    CFRunLoopAddObserver(CFRunLoopGetMain(), observer, kCFRunLoopCommonModes);
    std::thread([=] {
      @autoreleasepool {
        sleep(2);
        int before = clicks, sent = 0, seen = 0, sentWith = 0, clicksWith = 0;
        std::set<std::string> owners;
        asked = true;
        auto ask = ^{ Ask(); answered = true; };
        if (worker) std::thread(ask).detach();
        else dispatch_async(dispatch_get_main_queue(), ask);
        double end = Now() + seconds;
        while (Now() < end) @autoreleasepool {
          bool open = asking && !Prompts().empty();
          for (auto& owner : Prompts()) owners.insert(owner);
          int had = clicks;
          for (NSEventType type : {NSEventTypeLeftMouseDown, NSEventTypeLeftMouseUp})
            [NSApp postEvent:[NSEvent mouseEventWithType:type location:NSMakePoint(100, 100) modifierFlags:0 timestamp:NSProcessInfo.processInfo.systemUptime windowNumber:number context:nil eventNumber:0 clickCount:1 pressure:1] atStart:NO];
          ++sent;
          usleep(100000);
          if (open) { ++seen; ++sentWith; clicksWith += clicks - had; }
          longest = MAX(longest.load(), Now() - turn);
        }
        std::string names;
        for (auto& owner : owners) names += owner + " ";
        printf("RESULT %s: prompt seen in %d of %d looks (%s), still unanswered %d\n", argv[1], seen, sent, names.c_str(), !answered.load());
        printf("RESULT %s: clicks handled %d of %d in all, %d of %d while the prompt was open, longest time without a turn of the main thread %.2f s\n", argv[1], clicks - before, sent, clicksWith, sentWith, longest.load());
        printf("ending the test with the prompt open\n");
        bool good = asking && seen > sent / 2 && !answered && (worker ? clicksWith >= sentWith - 1 : clicksWith <= 1);
        _exit(good ? 0 : 1);
      }
    }).detach();
    [NSApp run];
  }
}
