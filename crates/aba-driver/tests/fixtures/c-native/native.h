#include <stdint.h>

int64_t busy(int64_t count);
int pause_us(unsigned int microseconds);
_Bool meet_workers(void);
unsigned long long text_length(const char *text);
int open_read_only(const char *path);
int write_text(const char *text);
int absolute(int value);
