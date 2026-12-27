/*
 * graviton: the heap of a JSRuntime.
 *
 * Memory comes from the system in segments of 1 MB that belong to one runtime,
 * so that a page returns all of it when it closes, and nothing of others lies
 * in between. A segment consists of pages of 4 KB. Small blocks share a slab of
 * one or more pages with others of the same size and kind, larger ones have
 * pages of their own, and the largest a segment of their own. What a page is
 * used for is in the table at the start of its segment, which is found through
 * the address: blocks need no header of the allocator.
 *
 * Objects of the garbage collector have slabs of their own. Going over these
 * finds all of them, which saves a list.
 */
#ifndef QUICKJS_HEAP_H
#define QUICKJS_HEAP_H

#include <stddef.h>
#include <stdint.h>
#include <stdbool.h>
#include <stdlib.h>
#include <string.h>
#ifdef _WIN32
#include <windows.h>
#else
#include <sys/mman.h>
#endif
#include "cutils.h"
#include "list.h"

enum {
    JS_BLOCK_DATA,
    JS_BLOCK_GC,
    JS_BLOCK_KIND_COUNT,
};

typedef enum {
    JS_GC_OBJ_TYPE_NONE, /* a free block or not a GC object (yet) */
    JS_GC_OBJ_TYPE_JS_OBJECT,
    JS_GC_OBJ_TYPE_FUNCTION_BYTECODE,
    JS_GC_OBJ_TYPE_SHAPE,
    JS_GC_OBJ_TYPE_VAR_REF,
    JS_GC_OBJ_TYPE_ASYNC_FUNCTION,
    JS_GC_OBJ_TYPE_JS_CONTEXT,
    JS_GC_OBJ_TYPE_DEAD, /* only the memory is left, see js_free_gc_block() */
} JSGCObjectTypeEnum;

/* What everything with a reference count begins with. Only GC objects have more
   than the count, and only JSObjects all of it. A free block has the place of
   the next one in 'ref_count'. */
#define JS_BLOCK_HEADER_FIELDS \
    int ref_count; \
    uint8_t gc_obj_type : 4; /* JSGCObjectTypeEnum for GC objects */ \
    uint8_t is_coro : 1; /* see JSVarRef. In an error: the text of the stack lacks its first line */ \
    uint8_t mark : 1; /* used by the cycle collector */ \
    uint8_t free_mark : 1; /* only used when freeing objects with cycles */ \
    uint8_t has_weak_ref : 1; /* there is a JSWeakTarget for it */ \
    uint8_t is_prototype : 1; /* object may be used as prototype */ \
    uint8_t extensible : 1; \
    uint8_t is_exotic : 1; /* true if object has exotic property handlers */ \
    uint8_t fast_array : 1; /* true if u.array is used for get/put (for JS_CLASS_ARRAY, JS_CLASS_ARGUMENTS, JS_CLASS_MAPPED_ARGUMENTS and typed arrays) */ \
    uint8_t is_constructor : 1; /* true if object is a constructor function */ \
    uint8_t is_uncatchable_error : 1; /* if true, error is not catchable */ \
    uint8_t tmp_mark : 1; /* used in JS_WriteObjectRec() */ \
    uint8_t is_HTMLDDA : 1; /* specific annex B IsHtmlDDA behavior */ \
    uint16_t class_id; /* see JS_CLASS_x */

typedef struct JSBlockHeader {
    JS_BLOCK_HEADER_FIELDS
} JSBlockHeader;

// gcc defines __SANITIZE_ADDRESS__ under -fsanitize=address, clang only
// answers __has_feature(address_sanitizer)
#if !defined(__SANITIZE_ADDRESS__) && defined(__has_feature)
#if __has_feature(address_sanitizer)
#define __SANITIZE_ADDRESS__ 1
#endif
#endif

#if defined(__SANITIZE_ADDRESS__) || defined(FORCE_GC_AT_MALLOC)
/* Every block has its own malloc(): ASan can then poison a freed block, and a
   GC-stress build (FORCE_GC_AT_MALLOC) exposes objects that were freed too
   early, instead of the slabs silently recycling them. */
#define JS_HEAP_PLAIN 1
#else
#define JS_HEAP_PLAIN 0
#endif

#define JS_SEG_SIZE    ((size_t)1 << 20)
#define JS_PAGE_SIZE   ((size_t)4096)
#define JS_SEG_PAGES   256
#define JS_SEG_FIRST   2   /* the pages before hold the table */
#define JS_RUN_MAX     64  /* pages. Larger blocks have a segment of their own */
#define JS_SEG_KEPT    8   /* segments that wait for the next runtime */

#define JS_SLAB_COUNT  44
#define JS_SLAB_MAX    4096 /* the largest block in a slab */
#define JS_SIZE_LARGE  0xfe /* JSPage.size_idx of a block with its own pages */
#define JS_SIZE_FREE   0xff /* and of a free page */

static const uint16_t js_slab_sizes[JS_SLAB_COUNT] = {
    8, 16, 24, 32, 40, 48, 56, 64, 72, 80, 88, 96, 104, 112, 120, 128,
    144, 160, 176, 192, 208, 224, 240, 256, 288, 320, 352, 384, 416, 448, 480, 512,
    640, 768, 896, 1024, 1280, 1536, 1792, 2048, 2560, 3072, 3584, 4096,
};

static inline unsigned js_slab_index(size_t size)
{
    size--;
    if (size < 128)
        return size / 8;
    else if (size < 256)
        return size / 16 + 8;
    else if (size < 512)
        return size / 32 + 16;
    else if (size < 1024)
        return size / 128 + 28;
    else if (size < 2048)
        return size / 256 + 32;
    else
        return size / 512 + 36;
}

static inline int js_slab_pages(unsigned size_idx)
{
    return size_idx < 32 ? 1 : size_idx < 36 ? 4 : 8;
}

/* A page. In a slab or large block of several, the first one speaks for all. */
typedef struct JSPage {
    struct list_head link; /* of a slab with free blocks, in JSHeap.slabs */
    uint32_t free;    /* place of a free block in the segment, 0 if there is none */
    uint16_t used;    /* blocks in use */
    uint16_t carved;  /* the memory after so many blocks has not been touched yet */
    uint16_t count;   /* blocks that there is room for */
    uint8_t size_idx; /* in js_slab_sizes, or JS_SIZE_LARGE, JS_SIZE_FREE */
    uint8_t kind;     /* JS_BLOCK_x */
    uint8_t back;     /* how many pages before this one the first one is */
    uint8_t pages;    /* of the slab or block; 1 if free */
    uint8_t resident; /* a free page that the system may still have memory for */
} JSPage;

typedef union JSSegment {
    struct {
        size_t size;      /* JS_SEG_SIZE unless there is a single, large block */
        uint32_t index;   /* in JSHeap.segs */
        uint16_t n_free;  /* free pages */
        uint16_t max_run; /* there are not more of them in a row */
        uint64_t free[JS_SEG_PAGES / 64];
        bool single;
    };
    JSPage pages[JS_SEG_PAGES];
} JSSegment;

typedef struct JSHeap {
    struct list_head slabs[JS_BLOCK_KIND_COUNT][JS_SLAB_COUNT]; /* with free blocks */
    JSSegment **segs; /* there may be NULLs in between */
    uint32_t seg_count, seg_size;
    uint32_t seg_hint; /* no segment before this one has a free page */
    size_t used, resident; /* pages: in use, and free but not returned */
    bool walk;      /* inside js_for_each_gc_object(): slabs stay */
    bool has_empty; /* slabs have become empty meanwhile */
    struct list_head plain; /* the blocks of GC objects with JS_HEAP_PLAIN */
    struct list_head *plain_next; /* where js_for_each_gc_object() goes on */
} JSHeap;

/* pages of all runtimes: in use, and free but not returned */
static size_t js_all_used, js_all_resident;
static void *js_seg_kept[JS_SEG_KEPT];

static inline void js_heap_count(JSHeap *h, ptrdiff_t used, ptrdiff_t resident)
{
    h->used += used;
    h->resident += resident;
    __atomic_fetch_add(&js_all_used, used, __ATOMIC_RELAXED);
    __atomic_fetch_add(&js_all_resident, resident, __ATOMIC_RELAXED);
}

static void js_heap_init(JSHeap *h)
{
    int i, k;
    memset(h, 0, sizeof(*h));
    for (k = 0; k < JS_BLOCK_KIND_COUNT; k++) {
        for (i = 0; i < JS_SLAB_COUNT; i++)
            init_list_head(&h->slabs[k][i]);
    }
    init_list_head(&h->plain);
}

/* ------------------------------------------------------------- segments */

static inline JSSegment *js_seg_of(const void *p)
{
    return (JSSegment *)((uintptr_t)p & ~(uintptr_t)(JS_SEG_SIZE - 1));
}

static inline JSPage *js_page_of(const void *p)
{
    JSPage *pg = &js_seg_of(p)->pages[(uintptr_t)p / JS_PAGE_SIZE % JS_SEG_PAGES];
    return pg - pg->back;
}

static inline uint8_t *js_page_start(const JSPage *pg)
{
    JSSegment *seg = js_seg_of(pg);
    return (uint8_t *)seg + (pg - seg->pages) * JS_PAGE_SIZE;
}

#ifdef _WIN32
/* address space that begins at a multiple of JS_SEG_SIZE. Windows can only
   release a whole VirtualAlloc reservation, so the base of the reservation is
   kept in one committed page right before the aligned segment. */
static void *js_seg_map(size_t size)
{
    uint8_t *base = VirtualAlloc(NULL, size + JS_SEG_SIZE, MEM_RESERVE, PAGE_READWRITE);
    uint8_t *q;

    if (!base)
        return NULL;
    /* strictly after base, so the page before q belongs to this reservation */
    q = (uint8_t *)(((uintptr_t)base + JS_PAGE_SIZE + JS_SEG_SIZE - 1) & ~(uintptr_t)(JS_SEG_SIZE - 1));
    if (!VirtualAlloc(q - JS_PAGE_SIZE, JS_PAGE_SIZE, MEM_COMMIT, PAGE_READWRITE) ||
        !VirtualAlloc(q, size, MEM_COMMIT, PAGE_READWRITE)) {
        VirtualFree(base, 0, MEM_RELEASE);
        return NULL;
    }
    *(uint8_t **)(q - JS_PAGE_SIZE) = base;
    return q;
}

static void js_seg_release(void *seg, size_t size)
{
    uint8_t *base = *(uint8_t **)((uint8_t *)seg - JS_PAGE_SIZE);
    (void)size;
    VirtualFree(base, 0, MEM_RELEASE);
}
#else
/* address space that begins at a multiple of JS_SEG_SIZE */
static void *js_seg_map(size_t size)
{
    const int prot = PROT_READ | PROT_WRITE, flags = MAP_PRIVATE | MAP_ANONYMOUS;
    uint8_t *p, *q;

    /* usually right below the last one, and then it fits */
    p = mmap(NULL, size, prot, flags, -1, 0);
    if (p == MAP_FAILED)
        return NULL;
    if (((uintptr_t)p & (JS_SEG_SIZE - 1)) == 0)
        return p;
    munmap(p, size);
    p = mmap(NULL, size + JS_SEG_SIZE, prot, flags, -1, 0);
    if (p == MAP_FAILED)
        return NULL;
    q = (uint8_t *)js_seg_of(p + JS_SEG_SIZE - 1);
    if (q != p)
        munmap(p, q - p);
    if (q != p + JS_SEG_SIZE)
        munmap(q + size, p + JS_SEG_SIZE - q);
    return q;
}

static void js_seg_release(void *seg, size_t size)
{
    munmap(seg, size);
}
#endif

static void js_seg_unmap(void *seg, size_t size)
{
    int i;
    if (size == JS_SEG_SIZE) {
        for (i = 0; i < JS_SEG_KEPT; i++) {
            void *none = NULL;
            if (__atomic_compare_exchange_n(&js_seg_kept[i], &none, seg, false,
                                            __ATOMIC_RELEASE, __ATOMIC_RELAXED)) {
                __atomic_fetch_add(&js_all_resident, JS_SEG_PAGES, __ATOMIC_RELAXED);
                return;
            }
        }
    }
    js_seg_release(seg, size);
}

static void *js_seg_take_kept(void)
{
    int i;
    void *seg;
    for (i = 0; i < JS_SEG_KEPT; i++) {
        if (__atomic_load_n(&js_seg_kept[i], __ATOMIC_RELAXED) &&
            (seg = __atomic_exchange_n(&js_seg_kept[i], NULL, __ATOMIC_ACQUIRE)) != NULL) {
            __atomic_fetch_sub(&js_all_resident, JS_SEG_PAGES, __ATOMIC_RELAXED);
            return seg;
        }
    }
    return NULL;
}

static JSSegment *js_seg_new(JSHeap *h, size_t size, bool single)
{
    JSSegment *seg = NULL;
    uint32_t i;
    bool kept = false;

    if (h->seg_count == h->seg_size) {
        uint32_t n = h->seg_size * 2 + 8;
        JSSegment **segs = realloc(h->segs, n * sizeof(segs[0]));
        if (!segs)
            return NULL;
        h->segs = segs;
        h->seg_size = n;
    }
    if (!single)
        seg = js_seg_take_kept();
    if (seg)
        kept = true;
    else if ((seg = js_seg_map(size)) == NULL)
        return NULL;
    memset(seg, 0, sizeof(JSPage) * JS_SEG_FIRST);
    seg->size = size;
    seg->single = single;
    for (i = 0; i < h->seg_count && h->segs[i]; i++)
        ;
    seg->index = i;
    h->segs[i] = seg;
    if (i == h->seg_count)
        h->seg_count++;
    if (!single) {
        for (i = JS_SEG_FIRST; i < JS_SEG_PAGES; i++) {
            seg->pages[i].size_idx = JS_SIZE_FREE;
            seg->pages[i].back = 0;
            seg->pages[i].pages = 1;
            seg->pages[i].resident = kept;
            seg->free[i / 64] |= (uint64_t)1 << i % 64;
        }
        seg->n_free = seg->max_run = JS_SEG_PAGES - JS_SEG_FIRST;
        if (seg->index < h->seg_hint)
            h->seg_hint = seg->index;
        if (kept)
            js_heap_count(h, 0, seg->n_free);
    }
    return seg;
}

static void js_seg_free(JSHeap *h, JSSegment *seg)
{
    h->segs[seg->index] = NULL;
    while (h->seg_count > 0 && !h->segs[h->seg_count - 1])
        h->seg_count--;
    js_seg_unmap(seg, seg->size);
}

/* ---------------------------------------------------------------- pages */

static inline bool js_page_is_free(const JSSegment *seg, int i)
{
    return seg->free[i / 64] >> i % 64 & 1;
}

static int js_seg_find(JSSegment *seg, int n)
{
    int i, run = 0;
    if (n == 1) {
        for (i = 0; i < JS_SEG_PAGES / 64; i++) {
            if (seg->free[i])
                return i * 64 + ctz64(seg->free[i]);
        }
        return -1;
    }
    for (i = JS_SEG_FIRST; i < JS_SEG_PAGES; i++) {
        if (!js_page_is_free(seg, i))
            run = 0;
        else if (++run == n)
            return i - n + 1;
    }
    return -1;
}

static void js_pages_take(JSHeap *h, JSSegment *seg, int first, int n, int size_idx)
{
    int i, resident = 0;
    for (i = first; i < first + n; i++) {
        seg->free[i / 64] &= ~((uint64_t)1 << i % 64);
        resident += seg->pages[i].resident;
        seg->pages[i].back = i - first;
        seg->pages[i].size_idx = size_idx;
    }
    seg->n_free -= n;
    js_heap_count(h, n, -resident);
}

static no_inline JSPage *js_pages_new(JSHeap *h, int n, int size_idx, int kind)
{
    JSSegment *seg;
    JSPage *pg;
    uint32_t s;
    int i = -1;

    while (h->seg_hint < h->seg_count &&
           (!h->segs[h->seg_hint] || h->segs[h->seg_hint]->n_free == 0))
        h->seg_hint++;
    for (s = h->seg_hint; s < h->seg_count; s++) {
        seg = h->segs[s];
        if (!seg || seg->n_free < n || seg->max_run < n)
            continue;
        i = js_seg_find(seg, n);
        if (i >= 0)
            break;
        seg->max_run = n - 1;
    }
    if (i < 0) {
        seg = js_seg_new(h, JS_SEG_SIZE, false);
        if (!seg)
            return NULL;
        i = JS_SEG_FIRST;
    }
    js_pages_take(h, seg, i, n, size_idx);
    pg = &seg->pages[i];
    pg->kind = kind;
    pg->pages = n;
    pg->free = 0;
    pg->used = 0;
    pg->carved = 0;
    return pg;
}

/* 'touched' of the pages have been written to */
static void js_pages_free_run(JSHeap *h, JSSegment *seg, int first, int n, int touched)
{
    int i, resident = 0;
    for (i = first; i < first + n; i++) {
        JSPage *pg = &seg->pages[i];
        pg->size_idx = JS_SIZE_FREE;
        pg->back = 0;
        pg->pages = 1;
        if (i < first + touched)
            pg->resident = 1;
        resident += pg->resident;
        seg->free[i / 64] |= (uint64_t)1 << i % 64;
    }
    seg->n_free += n;
    seg->max_run = JS_SEG_PAGES;
    if (seg->index < h->seg_hint)
        h->seg_hint = seg->index;
    js_heap_count(h, -n, resident);
}

static no_inline void js_slab_free(JSHeap *h, JSPage *pg)
{
    JSSegment *seg = js_seg_of(pg);
    list_del(&pg->link);
    js_pages_free_run(h, seg, pg - seg->pages, pg->pages,
                      (pg->carved * js_slab_sizes[pg->size_idx] + JS_PAGE_SIZE - 1) / JS_PAGE_SIZE);
}

/* --------------------------------------------------------------- blocks */

#if JS_HEAP_PLAIN

typedef struct JSPlainBlock {
    struct list_head link; /* if a GC object */
    size_t size;
    size_t kind;
    uint8_t data[];
} JSPlainBlock;

static inline JSPlainBlock *js_plain_of(const void *p)
{
    return container_of(p, JSPlainBlock, data);
}

static inline size_t js_block_size(const void *p)
{
    return js_plain_of(p)->size;
}

static inline void *js_block_new(JSHeap *h, size_t size, int kind, size_t *psize)
{
    JSPlainBlock *b;
    size = (size + 7) & ~(size_t)7;
    b = malloc(sizeof(*b) + size);
    if (!b)
        return NULL;
    b->size = *psize = size;
    b->kind = kind;
    if (kind == JS_BLOCK_GC) {
        list_add(&b->link, &h->plain);
        ((JSBlockHeader *)b->data)->gc_obj_type = JS_GC_OBJ_TYPE_NONE;
    }
    return b->data;
}

static inline size_t js_block_free(JSHeap *h, void *p)
{
    JSPlainBlock *b = js_plain_of(p);
    size_t size = b->size;
    if (b->kind == JS_BLOCK_GC) {
        if (h->plain_next == &b->link)
            h->plain_next = b->link.next;
        list_del(&b->link);
    }
    free(b);
    return size;
}

static void *js_block_resize(JSHeap *h, void *p, size_t size)
{
    JSPlainBlock *b = js_plain_of(p);
    size_t real;
    void *q = js_block_new(h, size, b->kind, &real);
    if (!q)
        return NULL;
    memcpy(q, p, real < b->size ? real : b->size);
    js_block_free(h, p);
    return q;
}

#else

static inline size_t js_large_size(const JSPage *pg)
{
    JSSegment *seg = js_seg_of(pg);
    return seg->single ? seg->size - JS_SEG_FIRST * JS_PAGE_SIZE : pg->pages * JS_PAGE_SIZE;
}

/* the room in a block */
static inline size_t js_block_size(const void *p)
{
    const JSPage *pg = js_page_of(p);
    return likely(pg->size_idx < JS_SLAB_COUNT) ? js_slab_sizes[pg->size_idx] : js_large_size(pg);
}

static no_inline JSPage *js_slab_new(JSHeap *h, unsigned size_idx, int kind)
{
    int n = js_slab_pages(size_idx);
    JSPage *pg = js_pages_new(h, n, size_idx, kind);
    if (!pg)
        return NULL;
    pg->count = n * JS_PAGE_SIZE / js_slab_sizes[size_idx];
    list_add(&pg->link, &h->slabs[kind][size_idx]);
    return pg;
}

/* Makes a list of the next blocks that have never been used, for one page of
   memory at a time. */
static no_inline uint32_t js_slab_carve(JSPage *pg)
{
    JSSegment *seg = js_seg_of(pg);
    uint32_t size = js_slab_sizes[pg->size_idx];
    uint32_t place = (pg - seg->pages) * JS_PAGE_SIZE + pg->carved * size, first = place;
    int i, n = min_int(max_int(JS_PAGE_SIZE / size, 1), pg->count - pg->carved);

    for (i = 0; i < n; i++, place += size) {
        JSBlockHeader *b = (JSBlockHeader *)((uint8_t *)seg + place);
        b->ref_count = i + 1 < n ? place + size : 0;
        if (pg->kind == JS_BLOCK_GC)
            b->gc_obj_type = JS_GC_OBJ_TYPE_NONE;
    }
    pg->carved += n;
    return first;
}

static no_inline void *js_large_new(JSHeap *h, size_t size, int kind, size_t *psize)
{
    size_t n = (size + JS_PAGE_SIZE - 1) / JS_PAGE_SIZE;
    JSBlockHeader *b;
    JSSegment *seg;
    JSPage *pg;

    if (size > SIZE_MAX / 2)
        return NULL;
    if (n <= JS_RUN_MAX) {
        pg = js_pages_new(h, n, JS_SIZE_LARGE, kind);
        if (!pg)
            return NULL;
    } else {
        seg = js_seg_new(h, (n + JS_SEG_FIRST) * JS_PAGE_SIZE, true);
        if (!seg)
            return NULL;
        pg = &seg->pages[JS_SEG_FIRST];
        pg->size_idx = JS_SIZE_LARGE;
        pg->kind = kind;
        pg->back = 0;
        pg->pages = JS_SEG_PAGES - JS_SEG_FIRST;
        js_heap_count(h, n, 0);
    }
    pg->used = pg->carved = pg->count = 1;
    *psize = n * JS_PAGE_SIZE;
    b = (JSBlockHeader *)js_page_start(pg);
    if (kind == JS_BLOCK_GC)
        b->gc_obj_type = JS_GC_OBJ_TYPE_NONE;
    return b;
}

static no_inline size_t js_large_free(JSHeap *h, JSPage *pg)
{
    JSSegment *seg = js_seg_of(pg);
    size_t size = js_large_size(pg);
    if (seg->single) {
        js_heap_count(h, -(ptrdiff_t)(size / JS_PAGE_SIZE), 0);
        js_seg_free(h, seg);
    } else {
        js_pages_free_run(h, seg, pg - seg->pages, pg->pages, pg->pages);
    }
    return size;
}

/* 'size' is not 0. The room in the block is returned in '*psize'. */
static inline void *js_block_new(JSHeap *h, size_t size, int kind, size_t *psize)
{
    unsigned size_idx;
    struct list_head *head;
    JSBlockHeader *b;
    JSSegment *seg;
    JSPage *pg;
    uint32_t place;

    if (unlikely(size > JS_SLAB_MAX))
        return js_large_new(h, size, kind, psize);
    size_idx = js_slab_index(size);
    *psize = js_slab_sizes[size_idx];
    head = &h->slabs[kind][size_idx];
    if (likely(head->next != head))
        pg = list_entry(head->next, JSPage, link);
    else if ((pg = js_slab_new(h, size_idx, kind)) == NULL)
        return NULL;
    seg = js_seg_of(pg);
    place = pg->free;
    if (unlikely(!place))
        place = js_slab_carve(pg);
    b = (JSBlockHeader *)((uint8_t *)seg + place);
    pg->free = b->ref_count;
    if (unlikely(++pg->used == pg->count))
        list_del(&pg->link);
    return b;
}

/* returns the size of the block */
static inline size_t js_block_free(JSHeap *h, void *p)
{
    JSPage *pg = js_page_of(p);
    JSBlockHeader *b = p;
    size_t size;

    if (unlikely(pg->size_idx >= JS_SLAB_COUNT))
        return js_large_free(h, pg);
    size = js_slab_sizes[pg->size_idx];
    if (pg->kind == JS_BLOCK_GC)
        b->gc_obj_type = JS_GC_OBJ_TYPE_NONE;
    b->ref_count = pg->free;
    pg->free = (uint8_t *)p - (uint8_t *)js_seg_of(p);
    /* at the end, so that slabs with few blocks get a chance to become empty */
    if (unlikely(pg->used-- == pg->count))
        list_add_tail(&pg->link, &h->slabs[pg->kind][pg->size_idx]);
    /* the last one with free blocks stays, as it is probably needed again soon */
    if (unlikely(pg->used == 0) && pg->link.next != pg->link.prev) {
        if (h->walk && pg->kind == JS_BLOCK_GC)
            h->has_empty = true;
        else
            js_slab_free(h, pg);
    }
    return size;
}

/* The block stays valid if there is no memory. */
static void *js_block_resize(JSHeap *h, void *p, size_t size)
{
    JSPage *pg = js_page_of(p);
    JSSegment *seg = js_seg_of(p);
    size_t old, real, n;
    void *q;

    if (pg->size_idx < JS_SLAB_COUNT) {
        old = js_slab_sizes[pg->size_idx];
        if (size <= old && js_slab_sizes[js_slab_index(size)] > old / 4 * 3)
            return p;
    } else {
        old = js_large_size(pg);
        n = (size + JS_PAGE_SIZE - 1) / JS_PAGE_SIZE;
        if (n * JS_PAGE_SIZE == old && size > JS_SLAB_MAX)
            return p;
        /* Only Linux can move a range in memory. The others allocate and copy below. */
#ifdef __linux__
        if (seg->single) {
            if (n > JS_RUN_MAX && size <= SIZE_MAX / 2) {
                /* moves the pages instead of copying them */
                size_t bytes = (n + JS_SEG_FIRST) * JS_PAGE_SIZE;
                uint32_t index = seg->index;
                void *to;
                if (n * JS_PAGE_SIZE < old) {
                    munmap((uint8_t *)seg + bytes, seg->size - bytes);
                } else {
                    to = js_seg_map(bytes);
                    if (!to)
                        return NULL;
                    seg = mremap(seg, seg->size, bytes, MREMAP_MAYMOVE | MREMAP_FIXED, to);
                    if (seg == MAP_FAILED) {
                        munmap(to, bytes);
                        return NULL;
                    }
                    h->segs[index] = seg;
                }
                seg->size = bytes;
                js_heap_count(h, (ptrdiff_t)n - (ptrdiff_t)(old / JS_PAGE_SIZE), 0);
                return (uint8_t *)seg + JS_SEG_FIRST * JS_PAGE_SIZE;
            }
        }
#endif
        /* A segment of its own is not divided: a smaller block goes elsewhere. */
        if (!seg->single && size > JS_SLAB_MAX && n <= JS_RUN_MAX) {
            int i, first = pg - seg->pages, have = pg->pages;
            if ((int)n < have) {
                pg->pages = n;
                js_pages_free_run(h, seg, first + n, have - n, have - n);
                return p;
            }
            for (i = first + have; i < first + (int)n && i < JS_SEG_PAGES; i++) {
                if (!js_page_is_free(seg, i))
                    break;
            }
            if (i == first + (int)n) {
                js_pages_take(h, seg, first + have, n - have, JS_SIZE_LARGE);
                for (i = have; i < (int)n; i++)
                    pg[i].back = i;
                pg->pages = n;
                return p;
            }
        }
    }
    q = js_block_new(h, size, pg->kind, &real);
    if (!q)
        return size <= old ? p : NULL;
    memcpy(q, p, real < old ? real : old);
    js_block_free(h, p);
    return q;
}

#endif /* !JS_HEAP_PLAIN */

/* ---------------------------------------------------------------- walks */

/* Goes over the GC objects. Objects may be freed meanwhile; new ones may be
   missed. The loop must not be left early. */
typedef struct JSHeapIter {
    JSHeap *heap;
    uint32_t seg, page;
    uint32_t size;
    uint8_t *block, *end;
} JSHeapIter;

static void js_slabs_free_empty(JSHeap *h, int kind)
{
    struct list_head *el, *el1;
    int i;
    for (i = 0; i < JS_SLAB_COUNT; i++) {
        list_for_each_safe(el, el1, &h->slabs[kind][i]) {
            JSPage *pg = list_entry(el, JSPage, link);
            if (pg->used == 0)
                js_slab_free(h, pg);
        }
    }
}

static inline JSBlockHeader *js_heap_next(JSHeapIter *it)
{
    JSHeap *h = it->heap;
#if JS_HEAP_PLAIN
    while (h->plain_next != &h->plain) {
        JSPlainBlock *b = list_entry(h->plain_next, JSPlainBlock, link);
        h->plain_next = b->link.next;
        if (((JSBlockHeader *)b->data)->gc_obj_type != JS_GC_OBJ_TYPE_NONE)
            return (JSBlockHeader *)b->data;
    }
    h->plain_next = NULL;
#else
    for (;;) {
        JSSegment *seg;
        JSPage *pg;
        while (it->block < it->end) {
            JSBlockHeader *b = (JSBlockHeader *)it->block;
            it->block += it->size;
            if (b->gc_obj_type != JS_GC_OBJ_TYPE_NONE)
                return b;
        }
        if (it->seg >= h->seg_count)
            break;
        seg = h->segs[it->seg];
        if (!seg || it->page >= JS_SEG_PAGES) {
            it->seg++;
            it->page = JS_SEG_FIRST;
            continue;
        }
        pg = &seg->pages[it->page];
        it->page += pg->pages;
        if (pg->size_idx != JS_SIZE_FREE && pg->kind == JS_BLOCK_GC) {
            it->block = js_page_start(pg);
            it->size = pg->size_idx == JS_SIZE_LARGE ? 1 : js_slab_sizes[pg->size_idx];
            it->end = it->block + pg->carved * it->size;
        }
    }
#endif
    h->walk = false;
    if (h->has_empty) {
        h->has_empty = false;
        js_slabs_free_empty(h, JS_BLOCK_GC);
    }
    return NULL;
}

static JSBlockHeader *js_heap_first(JSHeapIter *it, JSHeap *h)
{
    assert(!h->walk);
    h->walk = true;
    h->plain_next = h->plain.next;
    it->heap = h;
    it->seg = 0;
    it->page = JS_SEG_FIRST;
    it->size = 1;
    it->block = it->end = NULL;
    return js_heap_next(it);
}

/* ------------------------------------------------------------- returning */

/* returns the kept segments to the system */
static void js_heap_drop_kept(void)
{
    void *seg;
    while ((seg = js_seg_take_kept()) != NULL)
        js_seg_release(seg, JS_SEG_SIZE);
}

/* returns the memory of free pages to the system */
static void js_heap_trim(JSHeap *h)
{
    uint32_t s;
    int i, j;

    if (h->walk)
        return;
    js_slabs_free_empty(h, JS_BLOCK_DATA);
    js_slabs_free_empty(h, JS_BLOCK_GC);
    for (s = 0; s < h->seg_count; s++) {
        JSSegment *seg = h->segs[s];
        if (!seg || seg->single)
            continue;
        for (i = JS_SEG_FIRST; i < JS_SEG_PAGES; i = j) {
            j = i + 1;
            if (!js_page_is_free(seg, i) || !seg->pages[i].resident)
                continue;
            while (j < JS_SEG_PAGES && js_page_is_free(seg, j) && seg->pages[j].resident)
                j++;
            js_heap_count(h, 0, i - j);
#ifdef __linux__
            /* Elsewhere free pages stay for reuse until the segment goes. */
            if (seg->n_free < JS_SEG_PAGES - JS_SEG_FIRST)
                madvise((uint8_t *)seg + i * JS_PAGE_SIZE, (j - i) * JS_PAGE_SIZE, MADV_DONTNEED);
#endif
            for (; i < j; i++)
                seg->pages[i].resident = 0;
        }
        if (seg->n_free == JS_SEG_PAGES - JS_SEG_FIRST) {
            h->segs[seg->index] = NULL;
            js_seg_release(seg, JS_SEG_SIZE);
        }
    }
    while (h->seg_count > 0 && !h->segs[h->seg_count - 1])
        h->seg_count--;
}

/* returns everything, also blocks in use */
static void js_heap_free_all(JSHeap *h)
{
    uint32_t s;
#if JS_HEAP_PLAIN
    struct list_head *el, *el1;
    list_for_each_safe(el, el1, &h->plain)
        free(list_entry(el, JSPlainBlock, link));
#endif
    for (s = 0; s < h->seg_count; s++) {
        if (h->segs[s])
            js_seg_unmap(h->segs[s], h->segs[s]->size);
    }
    js_heap_count(h, -(ptrdiff_t)h->used, -(ptrdiff_t)h->resident);
    free(h->segs);
    h->segs = NULL;
    h->seg_count = h->seg_size = 0;
}

#endif /* QUICKJS_HEAP_H */
