/*
 * Fingerprint NIF: finds the longest stretch two chromaprint fingerprints share, for intro and
 * credits detection (Thalia.Segments.Matcher). Plain C, no libraries: it is the inner loop that
 * would take seconds per pair of episodes in Erlang.
 */
#include <stdint.h>
#include <string.h>

#include <erl_nif.h>

/* An item that matches nothing: Thalia.Segments.Matcher puts it where the audio is silent. */
#define SILENT 0x7FFFFFFFu
/* Items differing in more bits than this don't match. */
#define MAX_BITS 6
/* Items that may fail to match inside a stretch without ending it. */
#define MAX_GAP 2

static ERL_NIF_TERM atom_nil;

typedef struct {
    long a_start;
    long a_end;
    long shift;
    long matched;
} Match;

static uint32_t item(const unsigned char *data, long i) {
    uint32_t value;
    memcpy(&value, data + i * 4, 4);
    return value;
}

/* Keeps the run from start to end at shift if it's long enough and longer than the best. */
static void better(Match *best, long start, long end, long matched, long shift, long min_items) {
    long length = end - start + 1;

    if(length < min_items || (best->a_start >= 0 && best->a_end - best->a_start + 1 >= length)) {
        return;
    }
    best->a_start = start;
    best->a_end = end;
    best->shift = shift;
    best->matched = matched;
}

/*
 * longest_shared(a, b, max_shift, min_items) -> nil | {a_start, a_end, b_start, b_end, matched}
 * a and b are fingerprints: 32-bit items, little-endian, as ffmpeg's chromaprint muxer writes
 * them raw. Tries every alignment of b against a within max_shift items, and returns the
 * longest run, of at least min_items, where items match (differ in at most MAX_BITS bits, and
 * neither is SILENT) with at most MAX_GAP misses in a row. Indexes are items, ends inclusive;
 * matched is how many items in the run matched. Raises ArgumentError for a binary whose size
 * isn't a multiple of 4, and a negative max_shift or min_items under 1.
 */
static ERL_NIF_TERM longest_shared_nif(ErlNifEnv *env, int argc, const ERL_NIF_TERM argv[]) {
    ErlNifBinary a;
    ErlNifBinary b;
    long max_shift;
    long min_items;
    Match best = {-1, -1, 0, 0};

    if(!enif_inspect_binary(env, argv[0], &a) || !enif_inspect_binary(env, argv[1], &b) ||
       a.size % 4 != 0 || b.size % 4 != 0 ||
       !enif_get_long(env, argv[2], &max_shift) || max_shift < 0 ||
       !enif_get_long(env, argv[3], &min_items) || min_items < 1) {
        return enif_make_badarg(env);
    }
    long a_length = (long) (a.size / 4);
    long b_length = (long) (b.size / 4);

    for(long shift = -max_shift; shift <= max_shift; shift++) {
        long from = shift < 0 ? -shift : 0;
        long to = a_length < b_length - shift ? a_length : b_length - shift;
        long run_start = -1;
        long last_match = -1;
        long matched = 0;
        long gap = 0;

        for(long i = from; i < to; i++) {
            uint32_t x = item(a.data, i);
            uint32_t y = item(b.data, i + shift);

            if(x != SILENT && y != SILENT && __builtin_popcount(x ^ y) <= MAX_BITS) {
                if(run_start < 0) {
                    run_start = i;
                    matched = 0;
                }
                last_match = i;
                matched++;
                gap = 0;
            } else if(run_start >= 0 && ++gap > MAX_GAP) {
                better(&best, run_start, last_match, matched, shift, min_items);
                run_start = -1;
            }
        }
        if(run_start >= 0) {
            better(&best, run_start, last_match, matched, shift, min_items);
        }
    }

    if(best.a_start < 0) {
        return atom_nil;
    }
    return enif_make_tuple5(env,
                            enif_make_long(env, best.a_start), enif_make_long(env, best.a_end),
                            enif_make_long(env, best.a_start + best.shift),
                            enif_make_long(env, best.a_end + best.shift),
                            enif_make_long(env, best.matched));
}

static int load_cb(ErlNifEnv *env, void **priv_data, ERL_NIF_TERM load_info) {
    atom_nil = enif_make_atom(env, "nil");
    return 0;
}

static ErlNifFunc nif_funcs[] = {
    {"longest_shared", 4, longest_shared_nif, ERL_NIF_DIRTY_JOB_CPU_BOUND},
};

ERL_NIF_INIT(Elixir.Thalia.Segments.Matcher.NIF, nif_funcs, load_cb, NULL, NULL, NULL)
