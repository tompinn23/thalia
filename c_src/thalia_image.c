/*
 * Image NIF: scales artwork down, and packs trickplay thumbnails into sheets, with libvips. Only the JPEG, PNG and WebP loaders may run (see
 * load_cb), so a downloaded file is never read as anything else. Every result is made from a
 * file and written to a file: nothing is cached in memory between calls.
 */
#include <string.h>

#include <erl_nif.h>
#include <vips/vips.h>

#define PATH_BYTES 4096

static ERL_NIF_TERM atom_ok;
static ERL_NIF_TERM atom_error;

/* Copies a path binary into buf as a C string. False for one that is too long or has a NUL. */
static int get_path(ErlNifEnv *env, ERL_NIF_TERM term, char buf[PATH_BYTES]) {
    ErlNifBinary path;

    if(!enif_inspect_binary(env, term, &path)) {
        return 0;
    }
    if(path.size >= PATH_BYTES || memchr(path.data, '\0', path.size) != NULL) {
        return 0;
    }
    memcpy(buf, path.data, path.size);
    buf[path.size] = '\0';
    return 1;
}

/*
 * {:error, message} with libvips' error text. The buffer is one for the whole VM, so if two
 * calls fail at the same moment a message can hold lines from both.
 */
static ERL_NIF_TERM vips_failure(ErlNifEnv *env) {
    char *text = vips_error_buffer_copy();
    size_t length = strlen(text);
    ERL_NIF_TERM message;

    /* libvips ends each line with a newline; drop the last one */
    if(length > 0 && text[length - 1] == '\n') {
        length--;
    }
    memcpy(enif_make_new_binary(env, length, &message), text, length);
    g_free(text);
    return enif_make_tuple2(env, atom_error, message);
}

/*
 * thumbnail(source, target, width, height) -> :ok | {:error, message}
 * Scales the image at source down to fit within width x height pixels, keeping its aspect ratio
 * and never scaling up, and writes it to target in the format target's extension names, keeping
 * only its ICC profile of its metadata. Raises ArgumentError for a path that isn't a binary, is
 * 4096 bytes or longer, or contains a NUL, and for a width or height under 1.
 */
static ERL_NIF_TERM thumbnail_nif(ErlNifEnv *env, int argc, const ERL_NIF_TERM argv[]) {
    char source[PATH_BYTES];
    char target[PATH_BYTES];
    int width;
    int height;
    VipsImage *out = NULL;
    int failed;

    if(!get_path(env, argv[0], source) || !get_path(env, argv[1], target)) {
        return enif_make_badarg(env);
    }
    if(!enif_get_int(env, argv[2], &width) || width < 1 ||
       !enif_get_int(env, argv[3], &height) || height < 1) {
        return enif_make_badarg(env);
    }

    /* VIPS_SIZE_DOWN: never upscale. */
    if(vips_thumbnail(source, &out, width,
                      "height", height,
                      "size", VIPS_SIZE_DOWN,
                      NULL)) {
        return vips_failure(env);
    }
    failed = vips_image_write_to_file(out, target, "keep", VIPS_FOREIGN_KEEP_ICC, NULL);
    g_object_unref(out);

    return failed ? vips_failure(env) : atom_ok;
}

/* Unrefs the first count images of tiles and frees the array. */
static void free_tiles(VipsImage **tiles, unsigned count) {
    for(unsigned i = 0; i < count; i++) {
        g_object_unref(tiles[i]);
    }
    g_free(tiles);
}

/*
 * sheet(sources, target, columns, rows) -> :ok | {:error, message}
 * Packs the images at sources, all the size of the first, into one image of columns x rows of
 * them, row by row, black where there are fewer than columns * rows, and writes it to target in
 * the format target's extension names, at quality 80 and without metadata. Raises ArgumentError
 * for an empty list or one longer than columns * rows, a path as thumbnail/3 refuses, and a
 * columns or rows under 1.
 */
static ERL_NIF_TERM sheet_nif(ErlNifEnv *env, int argc, const ERL_NIF_TERM argv[]) {
    char path[PATH_BYTES];
    char target[PATH_BYTES];
    unsigned count;
    int columns;
    int rows;
    ERL_NIF_TERM list = argv[0];
    ERL_NIF_TERM head;
    VipsImage **tiles;
    VipsImage *joined = NULL;
    VipsImage *sheet = NULL;
    int width;
    int height;
    int failed;

    if(!enif_get_int(env, argv[2], &columns) || columns < 1 ||
       !enif_get_int(env, argv[3], &rows) || rows < 1) {
        return enif_make_badarg(env);
    }
    if(!enif_get_list_length(env, list, &count) || count == 0 ||
       (long long) count > (long long) columns * rows || !get_path(env, argv[1], target)) {
        return enif_make_badarg(env);
    }

    tiles = g_new0(VipsImage *, count);
    for(unsigned i = 0; i < count; i++) {
        enif_get_list_cell(env, list, &head, &list);
        if(!get_path(env, head, path)) {
            free_tiles(tiles, i);
            return enif_make_badarg(env);
        }
        if(!(tiles[i] = vips_image_new_from_file(path, NULL))) {
            free_tiles(tiles, i);
            return vips_failure(env);
        }
    }
    width = tiles[0]->Xsize * columns;
    height = tiles[0]->Ysize * rows;

    failed = vips_arrayjoin(tiles, &joined, (int) count, "across", columns, NULL);
    free_tiles(tiles, count);
    if(failed) {
        return vips_failure(env);
    }
    /* A last sheet with fewer tiles keeps the full size, so every sheet has the same layout. */
    failed = vips_embed(joined, &sheet, 0, 0, width, height, "extend", VIPS_EXTEND_BLACK, NULL);
    g_object_unref(joined);
    if(failed) {
        return vips_failure(env);
    }
    failed = vips_image_write_to_file(sheet, target, "Q", 80, "keep", VIPS_FOREIGN_KEEP_NONE, NULL);
    g_object_unref(sheet);

    return failed ? vips_failure(env) : atom_ok;
}

/* The loaders a file may be read with: every other one is blocked. */
static const char *allowed_loaders[] = {
    "VipsForeignLoadJpeg",
    "VipsForeignLoadPng",
    "VipsForeignLoadWebp",
};

static int load_cb(ErlNifEnv *env, void **priv_data, ERL_NIF_TERM load_info) {
    atom_ok = enif_make_atom(env, "ok");
    atom_error = enif_make_atom(env, "error");

    if(VIPS_INIT("thalia")) {
        return 1;
    }
    /* Results are kept on disk by the caller; libvips' operation cache would only hold
     * decoded images in memory. */
    vips_cache_set_max(0);
    /* One thread per call: the VM already runs a call per dirty CPU scheduler. */
    vips_concurrency_set(1);

    vips_operation_block_set("VipsForeignLoad", TRUE);
    for(size_t i = 0; i < sizeof allowed_loaders / sizeof allowed_loaders[0]; i++) {
        vips_operation_block_set(allowed_loaders[i], FALSE);
    }
    return 0;
}

static ErlNifFunc nif_funcs[] = {
    {"thumbnail", 4, thumbnail_nif, ERL_NIF_DIRTY_JOB_CPU_BOUND},
    {"sheet", 4, sheet_nif, ERL_NIF_DIRTY_JOB_CPU_BOUND},
};

ERL_NIF_INIT(Elixir.Thalia.ImageResizer.NIF, nif_funcs, load_cb, NULL, NULL, NULL)
