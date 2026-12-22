#include "recorder.h"

#include <stdatomic.h>
#include <stdio.h>
#include <string.h>

#define UNKNOWN_MODULE 0xffffull
#define FRAME_OFFSET_MASK 0xffffffffffffull

static const struct tripwire_platform *system_calls;
static struct tripwire_table *table;
static uint64_t owner;
static int every_thread;
static atomic_flag writing = ATOMIC_FLAG_INIT;
static __thread int inside __attribute__((tls_model("initial-exec")));

static void copy_text(char *into, size_t room, const char *from) {
  size_t length = from ? strnlen(from, room - 1) : 0;
  if (length) memcpy(into, from, length);
  into[length] = 0;
}

static uint64_t mix(uint64_t hash, uint64_t value) {
  hash ^= value;
  hash *= 0x100000001b3ull;
  return hash ^ (hash >> 29);
}

void tripwire_start(const struct tripwire_platform *platform, const char *folder, const char *program, int all_threads) {
  char path[1024];
  const char *name = strrchr(program, '/');
  uint64_t process = platform->process();
  snprintf(path, sizeof path, "%s/%llu-%.80s.tripwire", folder, (unsigned long long)process, name ? name + 1 : program);
  struct tripwire_table *mapped = platform->map(path, sizeof(struct tripwire_table));
  if (!mapped) return;
  mapped->header_bytes = (uint32_t)offsetof(struct tripwire_table, modules);
  mapped->module_bytes = sizeof(struct tripwire_module);
  mapped->entry_bytes = sizeof(struct tripwire_entry);
  mapped->max_modules = TRIPWIRE_MAX_MODULES;
  mapped->max_entries = TRIPWIRE_MAX_ENTRIES;
  mapped->max_frames = TRIPWIRE_MAX_FRAMES;
  mapped->max_journal = TRIPWIRE_MAX_JOURNAL;
  mapped->pid = process;
  mapped->all_threads = (uint64_t)all_threads;
  copy_text(mapped->program, sizeof mapped->program, program);
  mapped->magic = TRIPWIRE_MAGIC;
  system_calls = platform;
  owner = process;
  every_thread = all_threads;
  atomic_thread_fence(memory_order_release);
  table = mapped;
}

int tripwire_watching(void) {
  if (!table || inside) return 0;
  if (every_thread) return system_calls->process() == owner;
  return system_calls->thread() == owner;
}

static uint64_t locate(uintptr_t address) {
  uint32_t index = 0;
  while (index < table->module_count && (address < table->modules[index].start || address >= table->modules[index].end)) index += 1;
  if (index == table->module_count) {
    if (index == TRIPWIRE_MAX_MODULES || !system_calls->module(address, &table->modules[index])) return (UNKNOWN_MODULE << 48) | (address & FRAME_OFFSET_MASK);
    table->module_count = index + 1;
  }
  return ((uint64_t)index << 48) | ((address - table->modules[index].bias) & FRAME_OFFSET_MASK);
}

static void journal(uint32_t entry) {
  struct tripwire_step *step = &table->journal[table->noted % TRIPWIRE_MAX_JOURNAL];
  step->entry = entry;
  step->thread = (uint32_t)system_calls->thread();
  __atomic_store_n(&table->noted, table->noted + 1, __ATOMIC_RELEASE);
}

static void store(enum tripwire_kind kind, const char *call, const char *target, const uintptr_t *stack, uint32_t depth, uint32_t unwound) {
  uint64_t hash = mix(0xcbf29ce484222325ull, (uint64_t)kind);
  for (const char *letter = call; *letter; letter += 1) hash = mix(hash, (uint8_t)*letter);
  for (const char *letter = target; *letter; letter += 1) hash = mix(hash, (uint8_t)*letter);
  for (uint32_t index = 0; index < depth; index += 1) hash = mix(hash, stack[index]);
  if (!hash) hash = 1;
  for (uint32_t probe = 0; probe < TRIPWIRE_MAX_ENTRIES; probe += 1) {
    uint32_t slot = (uint32_t)((hash + probe) % TRIPWIRE_MAX_ENTRIES);
    struct tripwire_entry *entry = &table->entries[slot];
    if (entry->hash == hash) {
      entry->count += 1;
      journal(slot);
      return;
    }
    if (entry->hash) continue;
    if (table->entry_count >= TRIPWIRE_MAX_ENTRIES * 7 / 8) break;
    entry->kind = kind;
    entry->count = 1;
    entry->frame_count = depth;
    entry->unwound = unwound;
    copy_text(entry->call, sizeof entry->call, call);
    copy_text(entry->target, sizeof entry->target, target);
    for (uint32_t index = 0; index < depth; index += 1) entry->frames[index] = locate(stack[index]);
    table->entry_count += 1;
    entry->hash = hash;
    journal(slot);
    return;
  }
  table->dropped += 1;
}

void tripwire_note(enum tripwire_kind kind, const char *call, const char *target) {
  uintptr_t stack[TRIPWIRE_MAX_FRAMES];
  uint32_t unwound = 0;
  char wanted[TRIPWIRE_TARGET_BYTES];
  inside = 1;
  copy_text(wanted, sizeof wanted, target);
  uint32_t depth = system_calls->backtrace(stack, TRIPWIRE_MAX_FRAMES, &unwound);
  while (atomic_flag_test_and_set_explicit(&writing, memory_order_acquire)) continue;
  store(kind, call, wanted, stack, depth, unwound);
  atomic_flag_clear_explicit(&writing, memory_order_release);
  inside = 0;
}

__attribute__((visibility("default"))) uint64_t ardia_tripwire_mark(void) {
  return table ? __atomic_load_n(&table->noted, __ATOMIC_ACQUIRE) : UINT64_MAX;
}

__attribute__((visibility("default"))) const struct tripwire_table *ardia_tripwire_table(void) { return table; }
