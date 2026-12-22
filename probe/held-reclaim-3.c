#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <link.h>
#include <linux/userfaultfd.h>
#include <poll.h>
#include <pthread.h>
#include <sched.h>
#include <stdatomic.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/ioctl.h>
#include <sys/mman.h>
#include <sys/syscall.h>
#include <unistd.h>

enum { PAGE = 4096, SPAN_UNIT = 4 * PAGE, MAX_SPAN = 4 * SPAN_UNIT, MOST = 8192, PASSES = 1024, OTHER_SIZE = 2500 };
enum { FLUSH_THREAD_CACHES = 0x4 };
enum Span { PARTLY, EMPTY };
enum Actor { MAIN, TRIM };
enum Expect { STUCK, FREE, UNKNOWN };

struct Scenario { enum Actor actor; int flags; enum Span span; enum Expect expect; };
static const struct Scenario SCENARIOS[] = {
    {MAIN, 0x9, PARTLY, FREE}, {MAIN, 0x9, EMPTY, FREE},
    {TRIM, 0x1, PARTLY, FREE}, {TRIM, 0x1, EMPTY, FREE},
    {MAIN, 0xb, PARTLY, STUCK}, {MAIN, 0xb, EMPTY, UNKNOWN},
    {TRIM, 0x7, PARTLY, STUCK}, {TRIM, 0x7, EMPTY, UNKNOWN},
};

typedef void *(*Instance)(void);
typedef void (*Reclaim)(void *, int);
typedef void (*Register)(void *, void *);
typedef void *(*Allocator)(unsigned long);

static uintptr_t base;
static void *reclaimer;
static Reclaim reclaim;
static int faults;
static char *blocks[MOST], *victim, *witness;
static char saved[PAGE];
static struct Scenario now;
static atomic_int main_tid, main_done, trim_done;

static void stop(const char *why) { dprintf(1, "SETUP FAILED: %s (errno %d)\n", why, errno); _exit(3); }

static uintptr_t offset(const char *name) {
  const char *text = getenv(name);
  if (!text || !*text) stop(name);
  return base + strtoull(text, NULL, 16);
}

static int executable(struct dl_phdr_info *info, size_t size, void *out) {
  (void)size;
  *(uintptr_t *)out = info->dlpi_addr;
  return 1;
}

static bool resident(char *page) {
  unsigned char in = 0;
  if (mincore(page, PAGE, &in)) stop("mincore");
  return in & 1;
}

static void *trims(void *arg) {
  (void)arg;
  reclaim(reclaimer, now.flags);
  atomic_store(&trim_done, 1);
  return NULL;
}

static void *handles_a_command(void *arg) {
  (void)arg;
  atomic_store(&main_tid, (int)syscall(SYS_gettid));
  if (now.actor == MAIN) for (int i = 0; i < PASSES; i++) reclaim(reclaimer, now.flags);
  else {
    for (int i = 0; i < 64; i++) *(volatile char *)malloc(OTHER_SIZE) = 1;
    reclaim(reclaimer, 0x9);
  }
  atomic_store(&main_done, 1);
  return NULL;
}

static bool fault_arrived(void) {
  struct pollfd ready = {.fd = faults, .events = POLLIN};
  if (poll(&ready, 1, 1) != 1) return false;
  struct uffd_msg message;
  if (read(faults, &message, sizeof message) != sizeof message || message.event != UFFD_EVENT_PAGEFAULT) stop("fault event");
  return true;
}

static const char *main_waits_for(void) {
  char path[64], line[64] = {0};
  int tid = atomic_load(&main_tid);
  if (!tid) return NULL;
  snprintf(path, sizeof path, "/proc/self/task/%d/syscall", tid);
  int file = open(path, O_RDONLY);
  if (file < 0) return NULL;
  ssize_t length = read(file, line, sizeof line - 1);
  close(file);
  if (length <= 0 || line[0] == 'r') return NULL;
  long call = strtol(line, NULL, 10);
  return call == SYS_futex ? "lock" : call == -1 ? "page" : NULL;
}

static void prepare(int size) {
  int count = size > 1000 ? 1024 : MOST;
  for (int i = 0; i < count; i++) {
    if (!(blocks[i] = malloc(size))) stop("malloc");
    memset(blocks[i], 1, size);
  }
  uintptr_t middle = (uintptr_t)blocks[count / 2];
  if (now.span == PARTLY) {
    victim = (char *)(middle & ~(uintptr_t)(PAGE - 1));
    for (int i = 0; i < count; i += 2) free(blocks[i]);
  } else {
    uintptr_t unit = middle & ~(uintptr_t)(SPAN_UNIT - 1);
    uintptr_t low = unit + SPAN_UNIT - MAX_SPAN, high = unit + MAX_SPAN;
    victim = (char *)unit;
    for (int i = 0; i < count; i++) {
      uintptr_t at = (uintptr_t)blocks[i];
      if (at + size > low && at < high) free(blocks[i]);
    }
  }
  witness = victim + PAGE;
  reclaim(reclaimer, FLUSH_THREAD_CACHES);
  if (now.span == EMPTY && !resident(witness)) stop("the empty span was returned before the test");
}

static int run(struct Scenario scenario, int size) {
  now = scenario;
  atomic_store(&main_tid, 0); atomic_store(&main_done, 0); atomic_store(&trim_done, 0);
  prepare(size);
  memcpy(saved, victim, PAGE);
  struct uffdio_register held = {.range = {(uintptr_t)victim, PAGE}, .mode = UFFDIO_REGISTER_MODE_MISSING};
  if (ioctl(faults, UFFDIO_REGISTER, &held)) stop("register");
  if (madvise(victim, PAGE, MADV_DONTNEED) || resident(victim)) stop("taking the page away");

  pthread_t trim, mainlike;
  bool fault = false;
  if (now.actor == TRIM) {
    pthread_create(&trim, NULL, trims, NULL);
    while (!fault && !atomic_load(&trim_done)) fault = fault_arrived();
  }
  pthread_create(&mainlike, NULL, handles_a_command, NULL);
  const char *waits = NULL;
  while (!atomic_load(&main_done) && !(fault && (waits = main_waits_for()))) {
    if (!fault) fault = fault_arrived(); else sched_yield();
  }
  bool before = atomic_load(&main_done);
  bool returned = !resident(witness);

  if (fault || now.span == PARTLY || !returned) {
    struct uffdio_copy copy = {.dst = (uintptr_t)victim, .src = (uintptr_t)saved, .len = PAGE};
    if (ioctl(faults, UFFDIO_COPY, &copy) && errno != EEXIST) stop("copy");
  }
  struct uffdio_range range = {(uintptr_t)victim, PAGE};
  if (ioctl(faults, UFFDIO_UNREGISTER, &range)) stop("unregister");
  if (now.actor == TRIM) pthread_join(trim, NULL);
  pthread_join(mainlike, NULL);

  bool good = now.expect == UNKNOWN || (now.expect == FREE ? before && !fault && (now.span == PARTLY || returned) : !before);
  dprintf(1, "%4d bytes  %-4s 0x%x  %-6s span | main finished before release: %-3s  page touched: %-3s  main waits: %-4s  span returned first: %-3s -> %s\n",
          size, now.actor == MAIN ? "main" : "trim", now.flags, now.span == EMPTY ? "empty" : "partly", before ? "yes" : "no",
          fault ? "yes" : "no", before || !waits ? "no" : waits, now.span == EMPTY ? (returned ? "yes" : "no") : "-",
          now.expect == UNKNOWN ? "no prediction" : good ? "as expected" : "NOT AS EXPECTED");
  return !good;
}

__attribute__((constructor)) static void probe(void) {
  if (!getenv("HELD_RECLAIM")) return;
  alarm(60);
  dl_iterate_phdr(executable, &base);
  faults = (int)syscall(SYS_userfaultfd, O_CLOEXEC | UFFD_USER_MODE_ONLY);
  struct uffdio_api api = {.api = UFFD_API};
  if (faults < 0 || ioctl(faults, UFFDIO_API, &api)) stop("userfaultfd");
  reclaimer = ((Instance)offset("INSTANCE"))();
  reclaim = (Reclaim)offset("RECLAIM");
  ((Register)offset("REGISTER"))(reclaimer, ((Allocator)offset("ALLOCATOR"))(0));
  int bad = 0;
  const int sizes[] = {4000, 100};
  for (int s = 0; s < 2; s++)
    for (size_t i = 0; i < sizeof SCENARIOS / sizeof *SCENARIOS; i++) bad |= run(SCENARIOS[i], sizes[s]);
  _exit(bad);
}
