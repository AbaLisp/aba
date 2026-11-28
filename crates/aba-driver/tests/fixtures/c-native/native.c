/* A C library the integration tests build with cc. It is both:
 *
 * - a plain C library: busy() stays in its own code for a while, for a
 *   :blocking call that is still running when a program ends;
 * - a native module (ABI v1): later-spin finishes a Later from a thread of
 *   its own, and later-garbage finishes one with bytes Aba cannot read. */
#include <fcntl.h>
#include <pthread.h>
#include <stdatomic.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

#include "native.h"

int64_t busy(int64_t n)
{
    volatile int64_t x = 0;
    for (int64_t i = 0; i < n; i++)
        x += i;
    return n;
}

int pause_us(unsigned int microseconds)
{
    return usleep(microseconds);
}

_Bool meet_workers(void)
{
    static atomic_int arrived;
    atomic_fetch_add(&arrived, 1);
    for (int attempt = 0; attempt < 2000; attempt++) {
        if (atomic_load(&arrived) >= 3) return 1;
        usleep(1000);
    }
    return 0;
}

unsigned long long text_length(const char *text)
{
    return strlen(text);
}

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

typedef struct { uint8_t *ptr; size_t len; size_t cap; } Bytes;
typedef struct {
    const void *context;
    uint64_t (*fresh)(const void *);
    void (*send)(const void *, uint64_t, const uint8_t *, size_t);
} SinkV1;
typedef struct {
    void *context;
    uint32_t (*call)(void *, uint64_t, const uint8_t *, size_t, Bytes *);
    void (*free)(Bytes);
    const SinkV1 *sink;
} HostV1;
typedef struct {
    uint32_t abi;
    void *context;
    Bytes source;
    Bytes names;
    uint32_t (*call)(void *, uint32_t, const uint8_t *, size_t, Bytes *,
                     const HostV1 *);
    void (*free)(Bytes);
    void (*release)(uint64_t);
} ModuleV1;

/* The codec's tags: a count of values first, then each value */
enum { INT = 2, LATER = 16 };

static Bytes copy_text(const char *text)
{
    size_t n = strlen(text);
    Bytes b = { malloc(n), n, n };
    memcpy(b.ptr, text, n);
    return b;
}

/* One Int, encoded as a single value */
static void one_int(uint8_t out[17], uint8_t tag, int64_t n)
{
    uint64_t one = 1;
    memcpy(out, &one, 8);
    out[8] = tag;
    memcpy(out + 9, &n, 8);
}

struct job { const SinkV1 *sink; uint64_t id; int64_t n; int garbage; };

static void *work(void *arg)
{
    struct job *job = arg;
    busy(job->n);
    uint8_t out[17];
    one_int(out, INT, job->n);
    /* garbage: a count with no value after it */
    size_t len = job->garbage ? 8 : sizeof out;
    job->sink->send(job->sink->context, job->id, out, len);
    free(job);
    return NULL;
}

static uint32_t call(void *ctx, uint32_t index, const uint8_t *args,
                     size_t len, Bytes *out, const HostV1 *host)
{
    (void)ctx;
    int64_t n = 0;
    if (len >= 17 && args[8] == INT)
        memcpy(&n, args + 9, 8);
    struct job *job = malloc(sizeof *job);
    job->sink = host->sink;
    job->id = host->sink->fresh(host->sink->context);
    job->n = n;
    job->garbage = index == 1;
    pthread_t thread;
    pthread_create(&thread, NULL, work, job);
    pthread_detach(thread);
    uint8_t *result = malloc(17);
    one_int(result, LATER, (int64_t)job->id);
    out->ptr = result;
    out->len = 17;
    out->cap = 17;
    return 0;
}

static void free_bytes(Bytes b) { free(b.ptr); }
static void release(uint64_t id) { (void)id; }

ModuleV1 aba_module_v1(void)
{
    ModuleV1 m;
    m.abi = 1;
    m.context = NULL;
    m.source = copy_text(
        "@[public (extern \"Rust\")]\n"
        "(contract later-spin [i64] Chan<i64>\n"
        "  \"Counts to n on a thread of its own, then gives n.\")\n"
        "@[public (extern \"Rust\")]\n"
        "(contract later-garbage [i64] Chan<i64>\n"
        "  \"Counts to n on a thread of its own, then sends bytes that are not a value.\")\n");
    m.names = copy_text("later-spin\nlater-garbage");
    m.call = call;
    m.free = free_bytes;
    m.release = release;
    return m;
}
