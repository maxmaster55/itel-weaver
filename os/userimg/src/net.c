/* Mobile data and HTTP(S) for WeaverOS on the stock kernel (docs/connectivity.md).
 *
 * The 2G/3G/4G stack, TCP/IP and TLS all live in the stock images and need
 * the stock kernel running (docs/calls-and-sms.md). This file drives them the way stock's
 * own background clients do:
 *
 *   data link   MMIAPIPDP_Active, exactly as the sales client fills it in
 *               (0x882f0f3e); the answer comes to a callback in T_P_APP.
 *   request     the DAPS HTTP client: HTTP_InitRequest -> INIT_CNF ->
 *               HTTP_GetRequest / HTTP_PostRequest -> HEADER_IND, DATA_IND...
 *               -> GET_CNF / POST_CNF -> HTTP_CloseRequest. It resolves the
 *               name, opens the socket and does TLS for https itself.
 *
 * Its answers are signals to the calling task, so host.c shows every P_APP
 * signal to wos_net_signal first and swallows the ones for our context.
 * One request at a time. Nothing here blocks; the shell polls the state.
 * No statics: the state block lives in the Host (0 bytes .data / .bss).
 *
 * NOT device-verified yet. Every stock address is in the firmware map. */
#include <stdint.h>
#include <stddef.h>
#include "fw.h"
#include "net.h"

#define APP_HANDLER   0x7e57u   /* our id in the PDP manager's list (stock uses 0x2d, 0x75...) */
#define HTTP_MODULE   0x7e57u   /* echoed back in INIT_CNF so we know it is ours */
#define HTTP_PARAM    0x574f0000u /* + a per-request number in the low half */
#define APP_INSTANCE  1u
#define PDP_TIMEOUT_MS  60000u
#define HTTP_TIMEOUT_MS 90000u  /* without any progress */
#define CLOSE_TIMEOUT_MS 10000u
#define BODY_MAX      (192u << 10)
#define HEAP_KEEP     (700u << 10) /* stock closes applets below ~600 KB free */

#define SCI_ALLOC ((void *(*)(uint32_t, uint32_t, const char *, uint32_t))FW_SCI_ALLOC_APP)
#define SCI_FREE  ((void (*)(void *, const char *, uint32_t))FW_SCI_FREE)
#define GET_TICK  ((uint32_t (*)(void))FW_SCI_GET_TICK)
#define SIM_STATUS ((uint32_t (*)(uint32_t))FW_PHONE_SIM_STATUS)
#define PDP_ACTIVE   ((uint32_t (*)(void *))FW_PDP_ACTIVE)
#define PDP_DEACTIVE ((uint32_t (*)(uint32_t))FW_PDP_DEACTIVE)
#define LINK_SETTING ((const uint8_t *(*)(uint32_t, uint32_t))FW_PDP_LINK_SETTING)
#define HTTP_INIT  ((uint32_t (*)(uint32_t, uint32_t, void *))FW_HTTP_INIT)
#define HTTP_GET   ((uint32_t (*)(uint32_t, void *, uint32_t))FW_HTTP_GET)
#define HTTP_POST  ((uint32_t (*)(uint32_t, void *, uint32_t))FW_HTTP_POST)
#define HTTP_HEADER_RSP ((uint32_t (*)(uint32_t, uint32_t, uint32_t, uint32_t, uint32_t, uint32_t))FW_HTTP_HEADER_RSP)
#define HTTP_SSL_RSP ((uint32_t (*)(uint32_t, uint32_t, uint32_t, uint32_t))FW_HTTP_SSL_CERT_RSP)
#define HTTP_CLOSE ((uint32_t (*)(uint32_t))FW_HTTP_CLOSE)

static uint32_t rd32(const uint8_t *p, uint32_t off) { return *(const uint32_t *)(p + off); }
static void wr32(uint8_t *p, uint32_t off, uint32_t v) { *(uint32_t *)(p + off) = v; }

static uint32_t heap_free(void) {
    volatile uint32_t *pool = (volatile uint32_t *)FW_APP_POOL_BASE;
    return pool[0] == FW_APP_POOL_MAGIC ? pool[2] : 0u;
}

/* Zeroed block from the stock app pool, or NULL when that would leave stock
 * short (its allocator asserts instead of failing). */
static void *take(uint32_t n) {
    n = (n + 3u) & ~3u;
    if (heap_free() < n + HEAP_KEEP) return NULL;
    uint32_t *p = (uint32_t *)SCI_ALLOC(n, FW_APP_POOL, "wos-net", 1);
    if (!p) return NULL;
    for (uint32_t i = 0; i < n / 4u; i++) p[i] = 0;
    return p;
}

static void drop(void *p) {
    if (p) SCI_FREE(p, "wos-net", 1);
}

static char *copy_str(const char *s, uint32_t n) {
    char *d = (char *)take(n + 1u);
    if (!d) return NULL;
    for (uint32_t i = 0; i < n; i++) d[i] = s[i];
    d[n] = 0;
    return d;
}

static void request_free(WosNet *n) {
    drop(n->url); n->url = NULL;
    drop(n->ctype); n->ctype = NULL;
    drop(n->post); n->post = NULL;
    n->post_len = 0;
}

static void body_free(WosNet *n) {
    drop(n->body); n->body = NULL;
    n->body_len = n->body_cap = 0;
}

/* Contexts we closed: their late signals are still ours to swallow (stock's
 * MMI has no handler for them). */
static void ctx_retire(WosNet *n, uint32_t ctx) {
    n->old_ctx[n->old_n++ & 3u] = ctx + 1u; /* +1: 0 means empty */
}

static int ctx_retired(const WosNet *n, uint32_t ctx) {
    for (int i = 0; i < 4; i++)
        if (n->old_ctx[i] == ctx + 1u) return 1;
    return 0;
}

static void context_close(WosNet *n) {
    if (n->ctx_live == 1u) {
        ctx_retire(n, n->ctx);
        (void)HTTP_CLOSE(n->ctx);
        n->ctx_live = 2u; /* closing: keep swallowing its signals until CLOSE_CNF */
        n->close_t0 = GET_TICK();
    }
}

static void http_fail(WosNet *n, uint32_t err, uint32_t detail) {
    context_close(n);
    request_free(n);
    body_free(n);
    n->http = WOS_HTTP_FAILED;
    n->stage = 0;
    n->err = err;
    n->detail = detail;
    n->changed = 1;
}

static void http_done(WosNet *n) {
    context_close(n);
    request_free(n);
    n->http = WOS_HTTP_DONE;
    n->stage = 0;
    n->changed = 1;
}

/* ------------------------------------------------------------ data link */

/* Stock's PDP manager calls this in T_P_APP while it handles the modem's
 * answer (inside the stock dispatch). */
static void pdp_cb(const uint8_t *msg) {
    WosNet *n = wos_net();
    if (!n || !msg) return;
    uint32_t id = rd32(msg, 0xc);
    if (id == FW_PDP_MSG_ACTIVE_CNF) {
        if (n->pdp != WOS_PDP_CONNECTING) return;
        uint32_t result = rd32(msg, 0x14);
        if (result == 0) {
            n->net_id = rd32(msg, 4);
            n->pdp = WOS_PDP_ON;
            n->pdp_err = 0;
        } else {
            n->pdp = WOS_PDP_FAILED;
            n->pdp_err = WOS_NET_E_PDP_FAILED;
            n->pdp_detail = result;
            (void)PDP_DEACTIVE(APP_HANDLER); /* as stock does after a refusal */
        }
        n->changed = 1;
    } else if (id == FW_PDP_MSG_DEACTIVE_IND) {
        /* The network dropped the link. (DEACTIVE_CNF only answers our own
         * MMIAPIPDP_Deactive, whose caller already set the state; acting on
         * it here could undo a reconnect started in the meantime.) */
        if (n->pdp == WOS_PDP_ON || n->pdp == WOS_PDP_CONNECTING) {
            n->pdp = WOS_PDP_FAILED;
            n->pdp_err = WOS_NET_E_OFFLINE;
            if (n->http == WOS_HTTP_BUSY) http_fail(n, WOS_NET_E_OFFLINE, 0);
        }
        n->changed = 1;
    }
}

/* This build has the data path (glue.c's weak version answers 0). */
uint32_t wos_net_available(void) { return 1; }

/* Start the data link. 0 = started (or already up), else a WOS_NET_E_*. */
int wos_net_connect(void) {
    WosNet *n = wos_net();
    if (!n) return WOS_NET_E_PDP_REFUSED;
    if (n->pdp == WOS_PDP_ON || n->pdp == WOS_PDP_CONNECTING) return 0;
    uint32_t sim = 2;
    for (uint32_t s = 0; s < 2u && sim == 2u; s++)
        if (SIM_STATUS(s) == 0) sim = s;
    if (sim == 2u) {
        n->pdp = WOS_PDP_FAILED;
        n->pdp_err = WOS_NET_E_NO_SIM;
        return WOS_NET_E_NO_SIM;
    }
    /* The APN of the SIM's first link setting; stock substitutes its own
     * default link when it has one. The string must outlive the call. */
    n->apn[0] = 0;
    const uint8_t *link = LINK_SETTING(sim, 0);
    if (link && link[FW_PDP_LINK_APN_SET]) {
        uint32_t i = 0;
        for (; i < sizeof n->apn - 1u && link[FW_PDP_LINK_APN_OFF + i]; i++)
            n->apn[i] = (char)link[FW_PDP_LINK_APN_OFF + i];
        n->apn[i] = 0;
    }
    uint32_t info_w[(FW_PDP_INFO_SIZE + 3u) / 4u + 1u];
    uint8_t *info = (uint8_t *)info_w;
    for (uint32_t i = 0; i < sizeof info_w / 4u; i++) info_w[i] = 0;
    wr32(info, 0x00, APP_HANDLER);
    wr32(info, 0x04, (uint32_t)n->apn);
    wr32(info, 0x10, sim);
    wr32(info, 0x54, 3);
    wr32(info, 0x5c, (uint32_t)pdp_cb);
    wr32(info, 0x64, 2);
    n->sim = sim;
    n->pdp = WOS_PDP_CONNECTING;
    n->pdp_err = 0;
    n->pdp_detail = 0;
    n->pdp_t0 = GET_TICK();
    n->changed = 1;
    if (PDP_ACTIVE(info) == 0) {
        /* The callback may already have run and set a state. */
        if (n->pdp == WOS_PDP_CONNECTING) {
            n->pdp = WOS_PDP_FAILED;
            n->pdp_err = WOS_NET_E_PDP_REFUSED;
        }
        return n->pdp == WOS_PDP_ON ? 0 : (int)n->pdp_err;
    }
    return 0;
}

/* host.c, when it hands the phone back to stock or shows a fault: nothing
 * of ours may stay open, and no timer of ours runs any more. */
void wos_net_stop(WosNet *n) {
    if (n->http == WOS_HTTP_BUSY) http_fail(n, WOS_NET_E_CANCELLED, 0);
    body_free(n);
    n->http = WOS_HTTP_IDLE;
    if (n->pdp == WOS_PDP_ON || n->pdp == WOS_PDP_CONNECTING) (void)PDP_DEACTIVE(APP_HANDLER);
    n->pdp = WOS_PDP_OFF;
}

void wos_net_disconnect(void) {
    WosNet *n = wos_net();
    if (!n) return;
    if (n->http == WOS_HTTP_BUSY) http_fail(n, WOS_NET_E_CANCELLED, 0);
    if (n->pdp == WOS_PDP_ON || n->pdp == WOS_PDP_CONNECTING) (void)PDP_DEACTIVE(APP_HANDLER);
    n->pdp = WOS_PDP_OFF;
    n->pdp_err = 0;
    n->changed = 1;
}

/* out[0] link state, [1] error, [2] stock detail, [3] SIM, [4] net id. */
void wos_net_status(uint32_t *out) {
    WosNet *n = wos_net();
    if (!out) return;
    out[0] = n ? n->pdp : WOS_PDP_OFF;
    out[1] = n ? n->pdp_err : WOS_NET_E_PDP_REFUSED;
    out[2] = n ? n->pdp_detail : 0;
    out[3] = n ? n->sim : 0;
    out[4] = n ? n->net_id : 0;
}

/* Copy the APN in use (for the test screen). Returns its length. */
uint32_t wos_net_apn(char *dst, uint32_t cap) {
    WosNet *n = wos_net();
    uint32_t i = 0;
    if (!n || !dst || !cap) return 0;
    for (; i + 1u < cap && n->apn[i]; i++) dst[i] = n->apn[i];
    dst[i] = 0;
    return i;
}

/* ----------------------------------------------------------------- HTTP */

/* Start a GET (body NULL) or a POST. The link must be up. max_body bounds
 * the answer kept in memory. 0 = started, else a WOS_NET_E_*. */
int wos_http_start(const char *url, uint32_t url_len, const char *ctype, uint32_t ctype_len,
                   const uint8_t *body, uint32_t body_len, uint32_t opt, uint32_t max_body) {
    WosNet *n = wos_net();
    if (!n || !url || url_len < 8u || url_len > 1024u) return WOS_NET_E_HTTP_REFUSED;
    if (n->http == WOS_HTTP_BUSY) return WOS_NET_E_HTTP_REFUSED;
    if (n->ctx_live) return WOS_NET_E_BUSY; /* the last context is still closing */
    if (n->pdp != WOS_PDP_ON) return WOS_NET_E_OFFLINE;
    if (body && (body_len > (64u << 10) || !ctype || !ctype_len || ctype_len > 128u))
        return WOS_NET_E_HTTP_REFUSED;
    if (max_body < 1024u) max_body = 1024u;
    if (max_body > BODY_MAX) max_body = BODY_MAX;

    request_free(n);
    body_free(n);
    n->url = copy_str(url, url_len);
    n->body = (uint8_t *)take(max_body);
    n->is_post = body != NULL;
    if (body) {
        n->ctype = copy_str(ctype, ctype_len);
        n->post = (uint8_t *)copy_str((const char *)body, body_len);
        n->post_len = body_len;
    }
    uint8_t *init = (uint8_t *)take(FW_HTTP_INIT_SIZE);
    if (!n->url || !n->body || !init || (body && (!n->ctype || !n->post))) {
        drop(init);
        request_free(n);
        body_free(n);
        return WOS_NET_E_MEMORY;
    }
    n->body_cap = max_body;
    wr32(init, 0x18, n->net_id);
    n->seq = (n->seq + 1u) & 0xffffu;
    uint32_t r = HTTP_INIT(HTTP_MODULE, HTTP_PARAM | n->seq, init);
    drop(init); /* stock copied it into its signal */
    if (r != 0) {
        request_free(n);
        body_free(n);
        return WOS_NET_E_HTTP_REFUSED;
    }
    n->http = WOS_HTTP_BUSY;
    n->stage = 1;
    n->err = n->detail = n->status = n->flags = 0;
    n->opt = opt;
    n->req_id = 0;
    n->t0 = GET_TICK();
    n->requests++;
    n->changed = 1;
    return 0;
}

/* INIT_CNF arrived: send the request itself. */
static void send_request(WosNet *n) {
    uint32_t size = n->is_post ? FW_HTTP_POST_SIZE : FW_HTTP_GET_SIZE;
    uint8_t *p = (uint8_t *)take(size + 8u);
    if (!p) { http_fail(n, WOS_NET_E_MEMORY, 0); return; }
    wr32(p, 0x00, (uint32_t)n->url);
    wr32(p, 0x04, (uint32_t)"*/*");
    wr32(p, 0x08, (uint32_t)"utf-8");
    wr32(p, 0x0c, (uint32_t)"en");
    wr32(p, 0x10, 2);
    wr32(p, 0x14, (uint32_t)"WeaverOS/1");
    uint32_t r;
    if (n->is_post) {
        /* As the sales client: no transfer style here, the answer to
         * HEADER_IND picks "into a buffer". */
        wr32(p, 0x44c, (uint32_t)n->ctype);
        wr32(p, 0x450, (uint32_t)n->post);
        wr32(p, 0x454, n->post_len);
        p[0x458] = 1;
        r = HTTP_POST(n->ctx, p, APP_INSTANCE);
    } else {
        /* As the TF upgrade client: style 1, the body arrives in DATA_IND. */
        wr32(p, 0x40, 1);
        p[0x44c] = 1;
        r = HTTP_GET(n->ctx, p, APP_INSTANCE);
    }
    drop(p);        /* stock deep-copied the parameters */
    request_free(n);
    if (r != 0) { http_fail(n, WOS_NET_E_HTTP_REFUSED, r); return; }
    n->stage = 2;
}

/* A signal the P_APP loop is about to dispatch. Returns 1 when it belongs
 * to our HTTP context (the caller swallows it; the loop frees it). */
int wos_net_signal(WosNet *n, const uint8_t *sig, uint32_t now) {
    uint32_t code = *(const uint16_t *)sig;
    if (code < FW_HTTP_SIG_FIRST || code > FW_HTTP_SIG_LAST) return 0;
    uint32_t size = *(const uint16_t *)(sig + 2);
    if (size < 0x14u) return 0;

    if (code == FW_HTTP_SIG_INIT_CNF) {
        if (size < 0x20u || rd32(sig, 0x14) != HTTP_MODULE || (rd32(sig, 0x18) & ~0xffffu) != HTTP_PARAM)
            return 0;
        n->signals++;
        uint32_t ctx = rd32(sig, 0x10), result = rd32(sig, 0x1c);
        if (n->http != WOS_HTTP_BUSY || n->stage != 1u || (rd32(sig, 0x18) & 0xffffu) != n->seq) {
            /* The answer to a request that was cancelled or timed out
             * before its context existed: close that context. */
            if (result == 0) { ctx_retire(n, ctx); (void)HTTP_CLOSE(ctx); }
            return 1;
        }
        if (result != 0) { http_fail(n, WOS_NET_E_HTTP_INIT, result); return 1; }
        n->ctx = ctx;
        n->ctx_live = 1;
        n->t0 = now;
        send_request(n);
        return 1;
    }
    if (!n->ctx_live || rd32(sig, 0x10) != n->ctx) return ctx_retired(n, rd32(sig, 0x10));
    n->signals++;
    if (code == FW_HTTP_SIG_CLOSE_CNF) {
        n->ctx_live = 0;
        n->changed = 1;
        return 1;
    }
    if (n->http != WOS_HTTP_BUSY || n->stage != 2u) return 1; /* late signal of a finished request */
    n->t0 = now;
    switch (code) {
    case FW_HTTP_SIG_REQUEST_ID:
        if (size >= 0x18u) n->req_id = rd32(sig, 0x14);
        break;
    case FW_HTTP_SIG_HEADER_IND:
        if (size < 0x20u) break;
        n->req_id = rd32(sig, 0x14);
        n->status = rd32(sig, 0x1c);
        if (n->is_post) (void)HTTP_HEADER_RSP(n->ctx, APP_INSTANCE, n->req_id, 1, 0, 0);
        n->changed = 1;
        break;
    case FW_HTTP_SIG_DATA_IND: {
        if (size < 0x28u) break;
        const uint8_t *data = (const uint8_t *)rd32(sig, 0x1c);
        uint32_t len = rd32(sig, 0x20);
        /* The data sits inside the signal, after its 0x28-byte head. */
        if (data < sig + 0x28u || len > size || data + len > sig + size) break;
        uint32_t room = n->body_cap - n->body_len;
        if (len > room) { len = room; n->flags |= WOS_HTTP_F_TRUNCATED; }
        for (uint32_t i = 0; i < len; i++) n->body[n->body_len + i] = data[i];
        n->body_len += len;
        n->changed = 1;
        break;
    }
    case FW_HTTP_SIG_GET_CNF:
    case FW_HTTP_SIG_POST_CNF:
        /* Same head as HEADER_IND; take the code from here if no header
         * signal came (layout of the CNF not proven). */
        if (!n->status && size >= 0x20u) {
            uint32_t s = rd32(sig, 0x1c);
            if (s >= 100u && s <= 599u) n->status = s;
        }
        http_done(n);
        break;
    case FW_HTTP_SIG_ERROR_IND:
        http_fail(n, WOS_NET_E_HTTP_ERROR, size >= 0x20u ? rd32(sig, 0x1c) : 0);
        break;
    case FW_HTTP_SIG_NEED_AUTH:
        http_fail(n, WOS_NET_E_AUTH, 0);
        break;
    case FW_HTTP_SIG_REDIRECT:
        n->flags |= WOS_HTTP_F_REDIRECT;
        break;
    case FW_HTTP_SIG_SSL_UNTRUST: {
        uint32_t req = size >= 0x18u ? rd32(sig, 0x14) : n->req_id;
        n->flags |= WOS_HTTP_F_UNTRUSTED;
        if (n->opt & WOS_HTTP_OPT_TRUST_ANY) {
            (void)HTTP_SSL_RSP(n->ctx, APP_INSTANCE, req, 1);
        } else {
            (void)HTTP_SSL_RSP(n->ctx, APP_INSTANCE, req, 0);
            http_fail(n, WOS_NET_E_CERT, 0);
        }
        break;
    }
    default:
        break; /* progress and the rest: nothing to do */
    }
    return 1;
}

/* Timeouts. Called on every live pass of the P_APP loop. */
void wos_net_tick(WosNet *n, uint32_t now) {
    if (n->pdp == WOS_PDP_CONNECTING && now - n->pdp_t0 >= PDP_TIMEOUT_MS) {
        (void)PDP_DEACTIVE(APP_HANDLER);
        n->pdp = WOS_PDP_FAILED;
        n->pdp_err = WOS_NET_E_PDP_TIMEOUT;
        n->changed = 1;
    }
    if (n->http == WOS_HTTP_BUSY && now - n->t0 >= HTTP_TIMEOUT_MS)
        http_fail(n, WOS_NET_E_TIMEOUT, n->stage);
    /* A close that is never confirmed must not block the next request. */
    if (n->ctx_live == 2u && now - n->close_t0 >= CLOSE_TIMEOUT_MS) n->ctx_live = 0;
}

/* out[0] state, [1] HTTP status, [2] bytes so far, [3] error, [4] stock
 * detail, [5] flags. */
void wos_http_status(uint32_t *out) {
    WosNet *n = wos_net();
    if (!out) return;
    out[0] = n ? n->http : WOS_HTTP_IDLE;
    out[1] = n ? n->status : 0;
    out[2] = n ? n->body_len : 0;
    out[3] = n ? n->err : 0;
    out[4] = n ? n->detail : 0;
    out[5] = n ? n->flags : 0;
}

/* Copy the finished answer out and go back to idle. Returns the length. */
uint32_t wos_http_take(uint8_t *dst, uint32_t cap) {
    WosNet *n = wos_net();
    if (!n || n->http == WOS_HTTP_BUSY) return 0;
    uint32_t len = n->body_len < cap ? n->body_len : cap;
    if (dst && n->body)
        for (uint32_t i = 0; i < len; i++) dst[i] = n->body[i];
    else
        len = 0;
    body_free(n);
    n->http = WOS_HTTP_IDLE;
    return len;
}

void wos_http_cancel(void) {
    WosNet *n = wos_net();
    if (n && n->http == WOS_HTTP_BUSY) http_fail(n, WOS_NET_E_CANCELLED, 0);
}
