#define _GNU_SOURCE
#include <dlfcn.h>
#include <stdio.h>
#include <string.h>
#include <stdlib.h>
typedef void (*proc)(void);
typedef unsigned int u;
#define IDS 65536
static unsigned char shader_reads[IDS], program_reads[IDS];
static const char MESSAGE[] = "error: Too many vertex shader storage blocks (1/0)\n";
static proc real(const char *name) {
  static proc (*get)(const char *);
  if (!get) {
    void *egl = dlopen("libEGL_real.so.1", RTLD_LAZY | RTLD_LOCAL);
    if (!egl) { fprintf(stderr, "shim: %s\n", dlerror()); abort(); }
    get = (proc (*)(const char *))dlsym(egl, "eglGetProcAddress");
  }
  return get(name);
}
#define REAL(type, name) static __typeof__(type) call; if (!call) call = (type)real(name)
static void get_integer(u what, int *out) {
  REAL(void (*)(u, int *), "glGetIntegerv");
  call(what, out);
  if (what == 0x90D6) *out = 0;
}
static void shader_source(u shader, int count, const char *const *text, const int *lengths) {
  REAL(void (*)(u, int, const char *const *, const int *), "glShaderSource");
  static void (*get)(u, u, int *);
  if (!get) get = (void (*)(u, u, int *))real("glGetShaderiv");
  int kind = 0;
  get(shader, 0x8B4F, &kind);
  int reads = 0;
  for (int i = 0; i < count; i++) {
    size_t length = lengths && lengths[i] >= 0 ? (size_t)lengths[i] : strlen(text[i]);
    if (memmem(text[i], length, " buffer ", 8)) reads = 1;
  }
  shader_reads[shader % IDS] = kind == 0x8B31 && reads;
  call(shader, count, text, lengths);
}
static void attach(u program, u shader) {
  REAL(void (*)(u, u), "glAttachShader");
  if (shader_reads[shader % IDS]) program_reads[program % IDS] = 1;
  call(program, shader);
}
static u create_program(void) {
  REAL(u (*)(void), "glCreateProgram");
  u program = call();
  program_reads[program % IDS] = 0;
  return program;
}
static void get_program(u program, u what, int *out) {
  REAL(void (*)(u, u, int *), "glGetProgramiv");
  call(program, what, out);
  if (!program_reads[program % IDS]) return;
  if (what == 0x8B82) { *out = 0; fprintf(stderr, "shim: refused program %u\n", program); }
  if (what == 0x8B84) *out = sizeof MESSAGE;
}
static void info_log(u program, int size, int *length, char *out) {
  REAL(void (*)(u, int, int *, char *), "glGetProgramInfoLog");
  if (!program_reads[program % IDS]) { call(program, size, length, out); return; }
  int n = snprintf(out, (size_t)size, "%s", MESSAGE);
  if (length) *length = n < size ? n : size - 1;
}
proc eglGetProcAddress(const char *name) {
  if (!strcmp(name, "glGetIntegerv")) return (proc)get_integer;
  if (!strcmp(name, "glShaderSource")) return (proc)shader_source;
  if (!strcmp(name, "glAttachShader")) return (proc)attach;
  if (!strcmp(name, "glCreateProgram")) return (proc)create_program;
  if (!strcmp(name, "glGetProgramiv")) return (proc)get_program;
  if (!strcmp(name, "glGetProgramInfoLog")) return (proc)info_log;
  return real(name);
}
