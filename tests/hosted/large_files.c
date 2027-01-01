/* Uses what glibc's headers give other names to, and macros which need GNU
 * extensions. Returns the number of the failed check. */
#define _GNU_SOURCE
#define _FILE_OFFSET_BITS 64
#include <dirent.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/resource.h>
#include <sys/stat.h>
#ifdef __linux__
#include <glob.h>
#include <sched.h>
#include <sys/epoll.h>
#endif

int main(void) {
    struct stat info;
    if (stat("/", &info) || !S_ISDIR(info.st_mode)) return 1;

    DIR *dir = opendir("/");
    struct dirent *entry;
    int found = 0;
    while ((entry = readdir(dir)))
        found += !strcmp(entry->d_name, ".");
    closedir(dir);
    if (found != 1) return 2;

    struct rlimit limit;
    if (getrlimit(RLIMIT_NOFILE, &limit) || !limit.rlim_cur) return 3;
    FILE *file = tmpfile();
    if (!file || fseeko(file, 100, SEEK_SET) || ftello(file) != 100) return 4;
    fclose(file);
    int n;
    if (sscanf("42", "%d", &n) != 1 || n != 42 || strtol("17", 0, 0) != 17) return 5;

#ifdef __linux__
    glob_t paths;
    if (glob("/", 0, NULL, &paths) || paths.gl_pathc != 1) return 6;
    globfree(&paths);

    cpu_set_t cpus;
    CPU_ZERO(&cpus);
    CPU_SET(3, &cpus);
    CPU_SET(70, &cpus);
    CPU_CLR(3, &cpus);
    if (CPU_ISSET(3, &cpus) || !CPU_ISSET(70, &cpus)) return 7;
    if (CPU_COUNT(&cpus) != 1) return 8;

    struct epoll_event event = {.events = EPOLLIN | EPOLLET};
    if (event.events != 0x80000001) return 9;
#endif
    return 0;
}
