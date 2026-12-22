#include "recorder.h"

#include <dlfcn.h>
#include <fcntl.h>
#include <mach-o/dyld.h>
#include <mach-o/loader.h>
#include <mach/mach.h>
#include <pthread.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/event.h>
#include <sys/mman.h>
#include <sys/mount.h>
#include <sys/param.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <unistd.h>
#include <xpc/xpc.h>

#define CREATING O_CREAT
#define ADDRESS_MASK 0x00007fffffffffffull

static uint64_t this_process(void) { return (uint64_t)getpid(); }

static uint64_t this_thread(void) {
  uint64_t thread = 0;
  if (pthread_main_np()) return this_process();
  pthread_threadid_np(NULL, &thread);
  return thread;
}

static struct tripwire_table *map_table(const char *path, size_t bytes) {
  int fd = open(path, O_RDWR | O_CREAT | O_EXCL | O_CLOEXEC, 0600);
  if (fd < 0) return NULL;
  void *mapped = MAP_FAILED;
  if (ftruncate(fd, (off_t)bytes) == 0) mapped = mmap(NULL, bytes, PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0);
  close(fd);
  return mapped == MAP_FAILED ? NULL : mapped;
}

static int find_module(uintptr_t address, struct tripwire_module *into) {
  Dl_info info;
  if (!dladdr((const void *)address, &info) || !info.dli_fbase) return 0;
  const struct mach_header_64 *header = info.dli_fbase;
  const char *at = (const char *)(header + 1);
  into->start = into->end = (uint64_t)header;
  for (uint32_t index = 0; index < header->ncmds; index += 1) {
    const struct load_command *command = (const struct load_command *)at;
    const struct segment_command_64 *segment = (const struct segment_command_64 *)at;
    if (command->cmd == LC_SEGMENT_64 && !strcmp(segment->segname, "__TEXT")) {
      into->end = into->start + segment->vmsize;
      into->bias = into->start - segment->vmaddr;
    } else if (command->cmd == LC_UUID) {
      into->id_length = 16;
      memcpy(into->id, ((const struct uuid_command *)at)->uuid, 16);
    }
    at += command->cmdsize;
  }
  snprintf(into->path, sizeof into->path, "%s", info.dli_fname);
  return address >= into->start && address < into->end;
}

static uint32_t backtrace_here(uintptr_t *into, uint32_t room, uint32_t *unwound) {
  pthread_t self = pthread_self();
  uintptr_t top = (uintptr_t)pthread_get_stackaddr_np(self);
  uintptr_t bottom = top - pthread_get_stacksize_np(self);
  const uintptr_t *frame = __builtin_frame_address(0);
  uint32_t count = 0;
  while (count < room && (uintptr_t)frame > bottom && (uintptr_t)(frame + 2) <= top && !((uintptr_t)frame & 7)) {
    uintptr_t back = frame[1] & ADDRESS_MASK;
    const uintptr_t *next = (const uintptr_t *)frame[0];
    if (!back) break;
    into[count] = back;
    count += 1;
    if (next <= frame) break;
    frame = next;
  }
  *unwound = count;
  return count;
}

static const struct tripwire_platform macos_calls = {
  .thread = this_thread,
  .process = this_process,
  .module = find_module,
  .backtrace = backtrace_here,
  .map = map_table,
};

__attribute__((constructor)) static void start(int count, const char **arguments) {
  const char *folder = getenv("ARDIA_TRIPWIRE_DIR");
  const char *threads = getenv("ARDIA_TRIPWIRE_THREADS");
  const char *only = getenv("ARDIA_TRIPWIRE_PROGRAM");
  char program[TRIPWIRE_PATH_BYTES];
  uint32_t room = sizeof program;
  if (!folder || !*folder || _NSGetExecutablePath(program, &room)) return;
  for (int index = 1; index < count; index += 1) {
    if (!strncmp(arguments[index], "--type=", 7)) return;
  }
  const char *name = strrchr(program, '/');
  if (only && *only && strcmp(name ? name + 1 : program, only)) return;
  tripwire_start(&macos_calls, folder, program, threads && !strcmp(threads, "all"));
}

struct replacement {
  const void *with;
  const void *what;
};

#define DEFINE(type, name, parameters) \
  static type tripwire_##name parameters; \
  __attribute__((used, section("__DATA,__interpose"))) static const struct replacement replace_##name = {(const void *)tripwire_##name, (const void *)name}; \
  static type tripwire_##name parameters

#define REAL(name) name

static int fd_info(int fd, struct stat *into) { return fstat(fd, into); }

static int fd_blocks(int fd) { return !(fcntl(fd, F_GETFL) & O_NONBLOCK); }

static int fd_peer(int fd, struct sockaddr *into, socklen_t *length) { return getpeername(fd, into, length); }

static void fd_path(int fd, char *into, size_t room) {
  char path[MAXPATHLEN] = "";
  if (fcntl(fd, F_GETPATH, path) < 0) snprintf(into, room, "fd");
  else snprintf(into, room, "%s", path);
}

#include "posix.h"

DEFINE(int, fcntl, (int fd, int command, ...)) {
  va_list rest;
  va_start(rest, command);
  void *argument = va_arg(rest, void *);
  va_end(rest);
  if ((command == F_FULLFSYNC || command == F_BARRIERFSYNC) && tripwire_watching()) note_flush(command == F_FULLFSYNC ? "F_FULLFSYNC" : "F_BARRIERFSYNC", fd);
  return fcntl(fd, command, argument);
}

static int waits_until(const struct timespec *timeout) { return !timeout || timeout->tv_sec || timeout->tv_nsec; }

HOOK(int, kevent, (int fd, const struct kevent *changes, int change_count, struct kevent *events, int event_count, const struct timespec *timeout), (fd, changes, change_count, events, event_count, timeout), if (event_count && waits_until(timeout)) note(TRIPWIRE_POLL, "kevent", "kqueue"))
HOOK(int, kevent64, (int fd, const struct kevent64_s *changes, int change_count, struct kevent64_s *events, int event_count, unsigned flags, const struct timespec *timeout), (fd, changes, change_count, events, event_count, flags, timeout), if (event_count && !(flags & KEVENT_FLAG_IMMEDIATE) && waits_until(timeout)) note(TRIPWIRE_POLL, "kevent64", "kqueue"))

extern const char *dyld_image_path_containing_address(const void *address);

static const char *asking_library(void) {
  uintptr_t stack[24];
  uint32_t unwound = 0;
  uint32_t depth = backtrace_here(stack, sizeof stack / sizeof *stack, &unwound);
  for (uint32_t index = 0; index < depth; index += 1) {
    const char *path = dyld_image_path_containing_address((const void *)stack[index]);
    const char *slash = path ? strrchr(path, '/') : NULL;
    const char *name = slash ? slash + 1 : path;
    if (name && strncmp(name, "libsystem_", 10) && strcmp(name, "libtripwire.dylib")) return name;
  }
  return "unknown";
}

static void note_message(const char *call, uint64_t options, uint64_t timeout, uint32_t id, int sends) {
  char target[TRIPWIRE_TARGET_BYTES];
  if (!(options & MACH_RCV_MSG) || ((options & MACH_RCV_TIMEOUT) && !timeout)) return;
  if (sends) snprintf(target, sizeof target, "message:%s:%u", asking_library(), id);
  else snprintf(target, sizeof target, "message:%s:receive", asking_library());
  note(TRIPWIRE_MESSAGE, call, target);
}

HOOK(mach_msg_return_t, mach_msg, (mach_msg_header_t *message, mach_msg_option_t options, mach_msg_size_t send_bytes, mach_msg_size_t receive_bytes, mach_port_name_t receive, mach_msg_timeout_t timeout, mach_port_name_t notify), (message, options, send_bytes, receive_bytes, receive, timeout, notify), note_message("mach_msg", (uint64_t)options, timeout, (options & MACH_SEND_MSG) ? (uint32_t)message->msgh_id : 0, options & MACH_SEND_MSG))

extern mach_msg_return_t mach_msg2_internal(void *message, uint64_t options, uint64_t bits_and_bytes, uint64_t ports, uint64_t voucher_and_id, uint64_t receive, uint64_t receive_bytes, uint64_t timeout) __attribute__((weak_import));
HOOK(mach_msg_return_t, mach_msg2_internal, (void *message, uint64_t options, uint64_t bits_and_bytes, uint64_t ports, uint64_t voucher_and_id, uint64_t receive, uint64_t receive_bytes, uint64_t timeout), (message, options, bits_and_bytes, ports, voucher_and_id, receive, receive_bytes, timeout), note_message("mach_msg2", options, timeout & 0xffffffffu, (uint32_t)(voucher_and_id >> 32), (options & MACH_SEND_MSG) != 0))

HOOK(xpc_object_t, xpc_connection_send_message_with_reply_sync, (xpc_connection_t connection, xpc_object_t message), (connection, message), note(TRIPWIRE_MESSAGE, "xpc_connection_send_message_with_reply_sync", xpc_connection_get_name(connection)))
HOOK(kern_return_t, semaphore_wait, (semaphore_t semaphore), (semaphore), note(TRIPWIRE_SEMAPHORE, "semaphore_wait", ""))
HOOK(kern_return_t, semaphore_timedwait, (semaphore_t semaphore, mach_timespec_t limit), (semaphore, limit), if (limit.tv_sec || limit.tv_nsec) note(TRIPWIRE_SEMAPHORE, "semaphore_timedwait", ""))
HOOK(intptr_t, dispatch_semaphore_wait, (dispatch_semaphore_t semaphore, dispatch_time_t limit), (semaphore, limit), if (limit != DISPATCH_TIME_NOW) note(TRIPWIRE_SEMAPHORE, "dispatch_semaphore_wait", ""))
HOOK(intptr_t, dispatch_group_wait, (dispatch_group_t group, dispatch_time_t limit), (group, limit), if (limit != DISPATCH_TIME_NOW) note(TRIPWIRE_SEMAPHORE, "dispatch_group_wait", ""))

extern int __ulock_wait(uint32_t operation, void *address, uint64_t value, uint32_t timeout);
extern int __ulock_wait2(uint32_t operation, void *address, uint64_t value, uint64_t timeout, uint64_t value2);
HOOK(int, __ulock_wait, (uint32_t operation, void *address, uint64_t value, uint32_t timeout), (operation, address, value, timeout), note(TRIPWIRE_LOCK, "ulock", timeout ? "with a limit" : ""))
HOOK(int, __ulock_wait2, (uint32_t operation, void *address, uint64_t value, uint64_t timeout, uint64_t value2), (operation, address, value, timeout, value2), note(TRIPWIRE_LOCK, "ulock", timeout ? "with a limit" : ""))
