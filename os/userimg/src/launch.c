/* WeaverOS-only boot: the stock kernel starts the hardware, then the UserImg
 * hands the whole phone to the standalone RAM WeaverOS (os/phone built with
 * STANDALONE=1, the same build that runs perfectly when loaded over USB).
 * No stock UI ever runs. No calls/SMS: the stock radio stack stops with it.
 *
 * Version 2 (2026-11-09). The first launcher (392cdcf) froze on the logo:
 *   - it copied the image to 0x80100000 with the stock MMU still on. That
 *     address is below the AP kernel (0x80E66000), in memory the AP kernel
 *     does not map and the modem (CP) side uses;
 *   - it busy-waited on the kernel tick inside the very first UI update to
 *     blink the backlight, which may never advance that early;
 *   - it was built before the strict-alignment rule (docs/history.md).
 * Now:
 *   1. on the first stock UI update (T_P_APP, kernel alive), allocate two
 *      blocks from the stock app pool: one for the image, one for the
 *      hand-off code below; copy both there (reading the blob demand-pages
 *      from NAND, which needs the kernel);
 *   2. check, with the CPU's own address translation (ATS1CPR), that both
 *      blocks sit at the same physical address as their virtual one, so the
 *      code keeps running when the MMU goes off. If not, or anything else
 *      looks wrong, give up and let the stock phone boot as normal;
 *   3. jump into the copied hand-off code, which masks all interrupts,
 *      cleans the caches, turns the MMU and caches off, copies the image to
 *      0x81000000 (inside the dead AP kernel's code area, see
 *      os/vendor/fpdoom/ums9117/entry.c STANDALONE_RAM_ADDR) and jumps to
 *      its ARM entry (+0x200) exactly as FDL does in RAM mode.
 * The RAM build stops the hardware watchdog first and blinks the backlight
 * at each start step (2: running, 3: own MMU, then pins, LCD, LCDC).
 */
#include <stdint.h>
#include <stddef.h>
#include "fw.h"

#define STOCK_DISPATCH ((void *(*)(void **))FW_STOCK_EXT_DISPATCH)
#define STOCK_UPDATE   ((int (*)(int))FW_STOCK_MMI_UPDATE)
#define STOCK_LCD      ((int (*)(int, int, int, int, int, int))FW_STOCK_GUILCD_FLUSH)
#define SCI_ALLOC      ((void *(*)(uint32_t, uint32_t, const char *, uint32_t))FW_SCI_ALLOC_APP)
#define POOL_MAGIC     (*(uint32_t volatile *)(FW_APP_POOL_BASE + 0u))
#define POOL_AVAIL     (*(uint32_t volatile *)(FW_APP_POOL_BASE + 8u))

#define RAM_WINDOW_LO  0x80f00000u   /* STANDALONE_RAM_ADDR in the RAM build */
#define RAM_WINDOW_HI  0x81b00000u   /* + STANDALONE_RAM_SIZE */
#define LOAD_ADDR      0x81000000u   /* image here; below it the RAM build's
                                        stack (grows down, ~1 MB) and MMU table */

extern const uint8_t wos_ram_image[];
extern const uint8_t wos_ram_image_end[];
extern const uint8_t wos_handoff_code[];
extern const uint8_t wos_handoff_code_end[];

#ifndef WOS_STOCK_KEY
void *wos_entry_ext_signal(void **signal) { return STOCK_DISPATCH(signal); }
#endif
int wos_entry_lcd_gate(int a, int b, int c, int d, int e, int f) { return STOCK_LCD(a, b, c, d, e, f); }

static uint32_t cpu_mode(void) {
    uint32_t v;
    __asm__ volatile("mrs %0, cpsr" : "=r"(v));
    return v & 0x1fu;
}

/* Physical address of va, or 1 if it does not translate (PAR.F). */
static uint32_t va_to_pa(uint32_t va) {
    uint32_t par;
    __asm__ volatile("mcr p15, 0, %1, c7, c8, 0\n\t"   /* ATS1CPR */
                     "isb\n\t"
                     "mrc p15, 0, %0, c7, c4, 0"       /* PAR */
                     : "=r"(par) : "r"(va) : "memory");
    if (par & 1u) return 1u;
    if (par & 2u)                                      /* supersection */
        return (par & 0xff000000u) | (va & 0x00ffffffu);
    return (par & 0xfffff000u) | (va & 0xfffu);
}

static int identity_mapped(uint32_t start, uint32_t len) {
    for (uint32_t a = start & ~0xfffu; a < start + len; a += 0x1000u)
        if (va_to_pa(a) != a) return 0;
    return va_to_pa(start + len - 1u) == start + len - 1u;
}

/*
 * LTE bring-up evidence (docs/lte.md): at the moment of hand-off, while the
 * stock kernel still owns the hardware, copy the LTE power/clock registers
 * (research/lte/power.md section 3, minus the unsafe 0x878 and memory
 * controller blocks), the shared handshake words 0x80467E00..0x80467FFF and
 * the head of the DSP ring at IRAM 0xE400 into the last page below
 * 0x84000000. Linux's RAM ends at 0x83FE0000 and the loader stays below it,
 * so the page survives into Linux:
 *   dd if=/dev/mem bs=4096 skip=$((0x83FFF)) count=1 | od -An -tx4
 * Layout (words): 'LTES', version 1, n, then n (address, value) pairs, then
 * 128 words of 0x80467E00.., then 32 words of 0xE400... An address that is
 * not identity-mapped under stock is skipped (value 0xBADADD00) and never
 * read. Reads only; nothing here writes the hardware.
 */
#define SNAP_PAGE 0x83fff000u
static const uint32_t snap_regs[] = {
    /* PMU */
    0x402B0000, 0x402B0028, 0x402B002C, 0x402B0030, 0x402B0034, 0x402B0038, 0x402B003C,
    0x402B0040, 0x402B0044, 0x402B0048, 0x402B004C, 0x402B0050, 0x402B00B0, 0x402B00C0,
    0x402B00C4, 0x402B00C8, 0x402B00CC, 0x402B00D0, 0x402B00D4, 0x402B0210, 0x402B0230,
    /* AON */
    0x402E0000, 0x402E0004, 0x402E0010, 0x402E006C, 0x402E00B0, 0x402E0114, 0x402E0130,
    0x402E0134, 0x402E0140, 0x402E0144, 0x402E0240, 0x402E0244, 0x402E0248, 0x402E024C,
    0x402E0250, 0x402E0254, 0x402E0524, 0x402E05E4,
    /* AHB */
    0x20E00010, 0x20E0000C, 0x20E00088, 0x20E0008C, 0x20E00090, 0x20E00094, 0x20E00098,
    0x20E0009C, 0x20E000A0,
};

static uint32_t snap_read(uint32_t a) {
    if (va_to_pa(a & ~0xfffu) != (a & ~0xfffu)) return 0xBADADD00u;
    return *(volatile uint32_t *)a;
}

static void lte_snapshot(void) {
    if (!identity_mapped(SNAP_PAGE, 0x1000u)) return;
    volatile uint32_t *o = (volatile uint32_t *)SNAP_PAGE;
    uint32_t n = sizeof(snap_regs) / sizeof(snap_regs[0]), k = 3;
    o[0] = 0x4c544553u;   /* 'LTES' */
    o[1] = 1u;
    o[2] = n;
    for (uint32_t i = 0; i < n; i++) {
        o[k++] = snap_regs[i];
        o[k++] = snap_read(snap_regs[i]);
    }
    for (uint32_t i = 0; i < 128u; i++) o[k++] = snap_read(0x80467e00u + 4u * i);
    for (uint32_t i = 0; i < 32u; i++) o[k++] = snap_read(0x0000e400u + 4u * i);
}

static int overlaps(uint32_t a, uint32_t alen, uint32_t b, uint32_t blen) {
    return a < b + blen && b < a + alen;
}

/* T_P_APP's TX_THREAD, as host.c finds it; NULL in any other thread. */
static uint32_t *app_thread(void) {
    uint32_t *thread = *(uint32_t **)FW_TX_CURRENT_THREAD;
    uintptr_t a = (uintptr_t)thread;
    if (a < FW_RAM_LO + 8u || a > FW_RAM_HI - 0x1000u || (a & 3u)) return NULL;
    if (thread[-2] != FW_TX_THREAD_TAG || thread[-1] != FW_P_APP_TASK_ID) return NULL;
    return thread;
}

/* One try per boot. The blob has no writable data, so the "tried" mark goes
 * in T_P_APP's entry-parameter word, which ThreadX reads once at thread
 * creation and never again (docs/history.md; host.c keeps its state pointer there). */
#define TRIED_MARK 0x574f5346u   /* 'WOSF' */

/* Dual boot (docs/calls-and-sms.md route B, docs/boot-flash-recovery.md), only in builds with
 * -DWOS_STOCK_KEY=<stock key code>, e.g. 0x30 for the 0 key. The image holds
 * both systems: the stock phone (this UserImg, unchanged) and Linux (the
 * blob). Which one runs is decided here, once per boot, after the kernel has
 * run WOS_STOCK_KEY_WINDOW_MS:
 *   - key WOS_STOCK_KEY held during the window: stock, this boot only;
 *   - key WOS_LINUX_KEY (1) during the window: Linux, ignoring the choice file;
 *   - otherwise the choice file E:\.weaveros\boot-stock on the SD card (Linux
 *     Settings > Operating system writes it): present = stock;
 *   - no card, or no file: Linux.
 * While stock runs, dialling WOS_LINUX_CODE (*#932837#, "WEAVER") deletes the
 * choice file and restarts the phone, so it comes back in Linux.
 * State lives in T_P_APP's entry-parameter word (the blob has no writable
 * data): TRIED_MARK, FORCE_MARK, or STAY_BASE | progress through the code.
 * Without the define nothing here is compiled. */
#ifdef WOS_STOCK_KEY
#ifndef WOS_STOCK_KEY_WINDOW_MS
#define WOS_STOCK_KEY_WINDOW_MS 8000u
#endif
#define WOS_LINUX_KEY   0x31u        /* the 1 key */
#define CARD_WAIT_MS    20000u       /* give stock this long to mount the card */
#define STAY_BASE       0x53544b00u  /* 'STK' + code progress in the low byte */
#define FORCE_MARK      0x574f534cu  /* 'WOSL': Linux, choice file ignored */
#define IS_STAY(w)      (((w) & 0xffffff00u) == STAY_BASE)

static const uint8_t linux_code[] = { '*', '#', '9', '3', '2', '8', '3', '7', '#' };
/* NUL-terminated UTF-16, the stock file system's names (stock mounts the SD
 * card as E:). */
static const uint16_t choice_file[] = { 'E', ':', '\\', '.', 'w', 'e', 'a', 'v', 'e', 'r', 'o', 's',
                                        '\\', 'b', 'o', 'o', 't', '-', 's', 't', 'o', 'c', 'k', 0 };
static const uint16_t card_root[] = { 'E', ':', '\\', '*', 0 };

static uint32_t tick(void) { return ((uint32_t (*)(void))FW_SCI_GET_TICK)(); }

static int choice_file_present(void) {
    uint32_t h = ((uint32_t (*)(const uint16_t *, uint32_t, uint32_t, uint32_t))FW_SFS_CREATE_FILE)(
        choice_file, FW_SFS_MODE_READ_EXISTING, 0, 0);
    if (!h) return 0;
    ((uint32_t (*)(uint32_t))FW_SFS_CLOSE_FILE)(h);
    return 1;
}

/* The card is mounted when its root can be listed (an empty card lists
 * nothing and counts as not ready; it then times out to Linux, which is
 * right: no choice file). find_data is 0x22c bytes, on T_P_APP's stack. */
static int card_ready(void) {
    uint32_t fd[0x22c / 4];
    for (uint32_t i = 0; i < sizeof fd / 4; i++) fd[i] = 0;
    uint32_t h = ((uint32_t (*)(const uint16_t *, void *))FW_SFS_FIND_FIRST)(card_root, fd);
    if (!h) return 0;
    ((uint32_t (*)(uint32_t))FW_SFS_FIND_CLOSE)(h);
    return 1;
}

static int key_down(const uint8_t *sig, uint32_t *key) {
    if ((uintptr_t)sig & 3u) return 0;
    if (*(const uint16_t *)sig != FW_SIG_KEY_DOWN ||
        *(const uint32_t *)(sig + 12) != FW_SIG_SENDER_KEYPAD)
        return 0;
    *key = *(const uint32_t *)(sig + 16);
    return 1;
}

void *wos_entry_ext_signal(void **signal) {
    uint32_t *th = app_thread();
    uint32_t key;
    if (!th || !signal || !*signal || !key_down((const uint8_t *)*signal, &key))
        return STOCK_DISPATCH(signal);
    uint32_t w = th[FW_THREAD_PARAM_WORD];
    if (IS_STAY(w)) {
        /* stock is running: follow the code; a wrong key restarts it (and
         * may itself be the code's first key) */
        uint32_t n = w & 0xffu;
        if (n >= sizeof linux_code) n = 0;
        if (key != linux_code[n]) n = 0;
        if (key == linux_code[n]) n++;
        if (n == sizeof linux_code) {
            ((uint32_t (*)(const uint16_t *, void *))FW_SFS_DELETE_FILE)(choice_file, 0);
            ((void (*)(void))FW_POWER_RESET)();   /* noreturn */
        }
        th[FW_THREAD_PARAM_WORD] = STAY_BASE | n;
    } else if (w != TRIED_MARK && w != FORCE_MARK) {
        if (key == (uint32_t)(WOS_STOCK_KEY)) th[FW_THREAD_PARAM_WORD] = STAY_BASE;
        else if (key == WOS_LINUX_KEY) th[FW_THREAD_PARAM_WORD] = FORCE_MARK;
    }
    return STOCK_DISPATCH(signal);
}
#endif

/* Every check passes or the stock phone boots unchanged. */
int wos_entry_mmi_update(int argument) {
    uint32_t *th = app_thread();
    if (!th || th[FW_THREAD_PARAM_WORD] == TRIED_MARK)
        return STOCK_UPDATE(argument);
#ifdef WOS_STOCK_KEY
    if (IS_STAY(th[FW_THREAD_PARAM_WORD]) || tick() < WOS_STOCK_KEY_WINDOW_MS)
        return STOCK_UPDATE(argument);
    if (th[FW_THREAD_PARAM_WORD] != FORCE_MARK) {
        if (choice_file_present()) {
            th[FW_THREAD_PARAM_WORD] = STAY_BASE;   /* stock, chosen in Linux */
            return STOCK_UPDATE(argument);
        }
        if (!card_ready() && tick() < CARD_WAIT_MS)
            return STOCK_UPDATE(argument);          /* card not mounted yet: ask again */
    }
#endif
    uint32_t size = (uint32_t)(wos_ram_image_end - wos_ram_image);
    uint32_t code = (uint32_t)(wos_handoff_code_end - wos_handoff_code);
    size = (size + 3u) & ~3u;
    code = (code + 3u) & ~3u;

    if (size < 0x1000u || size > RAM_WINDOW_HI - LOAD_ADDR - 0x400000u ||
        wos_ram_image[0] != 'D' || wos_ram_image[1] != 'H' ||
        wos_ram_image[2] != 'T' || wos_ram_image[3] != 'B' ||
        code < 16u || code > 0x400u)
        return STOCK_UPDATE(argument);
#if WOS_LAUNCH_AFTER_MS
    /* diagnostic builds: let the stock OS run this long before taking over */
    if (((uint32_t (*)(void))FW_SCI_GET_TICK)() < WOS_LAUNCH_AFTER_MS)
        return STOCK_UPDATE(argument);
#endif
    /* privileged (not User mode), or the hand-off cannot touch the MMU */
    if (cpu_mode() == 0x10u)
        return STOCK_UPDATE(argument);
    /* the pool asserts instead of failing, so ask only when it has room */
    if (POOL_MAGIC != FW_APP_POOL_MAGIC || POOL_AVAIL < size + code + 0x40000u)
        return STOCK_UPDATE(argument);

    /* from here on, failing leaks the blocks: never try twice */
    th[FW_THREAD_PARAM_WORD] = TRIED_MARK;
    uint32_t *stage = (uint32_t *)SCI_ALLOC(size, FW_APP_POOL, "weaveros-image", 1);
    uint32_t *tramp = (uint32_t *)SCI_ALLOC(code + 64u, FW_APP_POOL, "weaveros-handoff", 1);
    if (!stage || !tramp) {
        if (stage) ((void (*)(void *))FW_SCI_FREE)(stage);
        if (tramp) ((void (*)(void *))FW_SCI_FREE)(tramp);
        return STOCK_UPDATE(argument);
    }
    uint32_t s = (uint32_t)stage, t = ((uint32_t)tramp + 31u) & ~31u;
    if ((s & 3u) || overlaps(t, code, LOAD_ADDR, size) ||
        overlaps(t, code, RAM_WINDOW_LO, LOAD_ADDR - RAM_WINDOW_LO) ||
        overlaps(s, size, RAM_WINDOW_LO, LOAD_ADDR - RAM_WINDOW_LO) ||
        !identity_mapped(s, size) || !identity_mapped(t, code)) {
        ((void (*)(void *))FW_SCI_FREE)(stage);
        ((void (*)(void *))FW_SCI_FREE)(tramp);
        return STOCK_UPDATE(argument);
    }

    const uint32_t *img = (const uint32_t *)wos_ram_image;
    for (uint32_t i = 0; i < size / 4u; i++) stage[i] = img[i];   /* demand-pages */
    const uint32_t *hc = (const uint32_t *)wos_handoff_code;
    uint32_t *td = (uint32_t *)t;
    for (uint32_t i = 0; i < code / 4u; i++) td[i] = hc[i];

    /* ARM-state entry (even address): r0 = staged image, r1 = load address,
     * r2 = bytes. It never returns. The copy reaches RAM because the code
     * cleans the whole data cache before it turns the caches off, and the
     * instruction cache is invalidated there too. */
    void (*go)(uint32_t, uint32_t, uint32_t) = (void (*)(uint32_t, uint32_t, uint32_t))t;
    /* the hand-off code was written as data: push it to the point of
     * unification and drop stale instructions before running it */
    for (uint32_t a = t & ~31u; a < t + code; a += 32u)
        __asm__ volatile("mcr p15, 0, %0, c7, c11, 1" :: "r"(a) : "memory"); /* DCCMVAU */
    __asm__ volatile("dsb\n\t"
                     "mcr p15, 0, %0, c7, c5, 0\n\t"   /* ICIALLU */
                     "mcr p15, 0, %0, c7, c5, 6\n\t"   /* BPIALL */
                     "dsb\n\tisb" :: "r"(0) : "memory");
    lte_snapshot();   /* written back by the hand-off's full cache clean */
    go(s, LOAD_ADDR, size);
    for (;;) {}
}
