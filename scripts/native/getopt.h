/* Minimal short-option parser for the Windows MSVC baresip executable.
 * MSVC has no system getopt.h. Kept local to src/main.c via static linkage. */
#ifndef ZAGSIP_GETOPT_H
#define ZAGSIP_GETOPT_H
#include <string.h>
static char *optarg;
static int optind = 1;
static int optopt;
static int getopt(int argc, char *const argv[], const char *options) {
    static const char *cursor;
    const char *option;
    char key;
    optarg = NULL;
    if (!cursor || !*cursor) {
        if (optind >= argc || argv[optind][0] != '-' || !argv[optind][1]) return -1;
        if (!strcmp(argv[optind], "--")) { ++optind; return -1; }
        cursor = argv[optind++] + 1;
    }
    key = *cursor++;
    optopt = key;
    option = strchr(options, key);
    if (!option || key == ':') return '?';
    if (option[1] == ':') {
        if (*cursor) { optarg = (char *)cursor; cursor = NULL; }
        else if (optind < argc) { optarg = argv[optind++]; cursor = NULL; }
        else { cursor = NULL; return '?'; }
    }
    return key;
}
#endif
