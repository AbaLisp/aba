/* C functions for the driver tests, compiled as a shared library. */
#include <fcntl.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

#include "native.h"

int open_read_only(const char *path)
{
    return open(path, O_RDONLY);
}

int write_text(const char *text)
{
    return write(STDOUT_FILENO, text, strlen(text)) >= 0;
}

int absolute(int value)
{
    return abs(value);
}
