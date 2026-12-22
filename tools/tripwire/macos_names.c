#include <dlfcn.h>
#include <mach-o/dyld.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static int slide_of(const char *path, intptr_t *slide) {
  for (int attempt = 0; attempt < 2; attempt += 1) {
    for (uint32_t image = 0; image < _dyld_image_count(); image += 1) {
      if (strcmp(_dyld_get_image_name(image), path)) continue;
      *slide = _dyld_get_image_vmaddr_slide(image);
      return 1;
    }
    if (attempt == 0 && !dlopen(path, RTLD_LAZY | RTLD_LOCAL)) return 0;
  }
  return 0;
}

int main(void) {
  char line[4096], held[4096] = "";
  intptr_t slide = 0;
  int known = 0;
  while (fgets(line, sizeof line, stdin)) {
    char *path = strchr(line, ' ');
    Dl_info info;
    if (!path) continue;
    *path = 0;
    path += 1;
    path[strcspn(path, "\n")] = 0;
    if (strcmp(path, held)) {
      snprintf(held, sizeof held, "%s", path);
      known = slide_of(path, &slide);
    }
    uintptr_t address = (uintptr_t)strtoull(line, NULL, 16) + (uintptr_t)slide;
    puts(known && dladdr((const void *)address, &info) && info.dli_sname ? info.dli_sname : "");
  }
  return 0;
}
