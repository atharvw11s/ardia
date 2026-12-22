#import <AppKit/AppKit.h>
#include <spawn.h>
#include <sys/wait.h>
extern char **environ;
static double now(void) { return clock_gettime_nsec_np(CLOCK_UPTIME_RAW) / 1e6; }
int main(int argc, char **argv) {
  @autoreleasepool {
    if (argc < 5) return 64;
    const double delay = atof(argv[1]);
    const BOOL term = strcmp(argv[2], "sigterm") == 0;
    const double limit = atof(argv[3]) * 1000;
    pid_t pid = 0;
    const double start = now();
    if (posix_spawn(&pid, argv[4], NULL, NULL, argv + 4, environ) != 0) return 65;
    while (now() - start < delay) usleep(500);
    double asked = 0;
    int status = 0;
    BOOL ended = NO;
    BOOL killed = NO;
    while (now() - start < limit + delay) {
      if (waitpid(pid, &status, WNOHANG) == pid) { ended = YES; break; }
      if (asked == 0) {
        if (term) {
          if (kill(pid, SIGTERM) == 0) asked = now() - start;
        } else {
          NSRunningApplication *app = [NSRunningApplication runningApplicationWithProcessIdentifier:pid];
          if (app && [app terminate]) asked = now() - start;
        }
      }
      usleep(asked == 0 ? 1000 : 5000);
    }
    const double took = now() - start;
    if (!ended) { killed = YES; kill(pid, SIGKILL); waitpid(pid, &status, 0); }
    printf("%.0f %.0f %.0f %s %d\n", delay, asked, took - asked, killed ? "hung" : WIFSIGNALED(status) ? "signal" : "exit",
           WIFSIGNALED(status) ? WTERMSIG(status) : WEXITSTATUS(status));
  }
  return 0;
}
