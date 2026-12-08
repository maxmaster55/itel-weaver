/* Mobile data and HTTP(S) for the hosted build (net.c, docs/connectivity.md). */
#ifndef WOS_NET_H
#define WOS_NET_H
#include <stdint.h>

enum { WOS_PDP_OFF = 0, WOS_PDP_CONNECTING = 1, WOS_PDP_ON = 2, WOS_PDP_FAILED = 3 };
enum { WOS_HTTP_IDLE = 0, WOS_HTTP_BUSY = 1, WOS_HTTP_DONE = 2, WOS_HTTP_FAILED = 3 };

/* Why the link or a request failed (shown to the user as plain words). */
enum {
    WOS_NET_E_NONE = 0,
    WOS_NET_E_NO_SIM = 1,       /* no usable SIM */
    WOS_NET_E_PDP_REFUSED = 2,  /* stock would not start the data link */
    WOS_NET_E_PDP_FAILED = 3,   /* the network refused it */
    WOS_NET_E_PDP_TIMEOUT = 4,
    WOS_NET_E_MEMORY = 5,
    WOS_NET_E_HTTP_REFUSED = 6, /* the stock HTTP client would not take it */
    WOS_NET_E_HTTP_INIT = 7,
    WOS_NET_E_HTTP_ERROR = 8,   /* stock error code in detail */
    WOS_NET_E_TIMEOUT = 9,
    WOS_NET_E_CERT = 10,        /* certificate not trusted by the phone */
    WOS_NET_E_AUTH = 11,
    WOS_NET_E_OFFLINE = 12,     /* the link is not up (or dropped) */
    WOS_NET_E_CANCELLED = 13,
    WOS_NET_E_BUSY = 14,        /* the last request is still closing */
};

#define WOS_HTTP_OPT_TRUST_ANY 1u  /* in: accept a certificate the phone cannot verify */
#define WOS_HTTP_F_UNTRUSTED   1u  /* out: the certificate was not verified */
#define WOS_HTTP_F_TRUNCATED   2u  /* out: the body was longer than the buffer */
#define WOS_HTTP_F_REDIRECT    4u  /* out: the server redirected */

typedef struct {
    uint32_t pdp, pdp_err, pdp_detail, net_id, pdp_t0, sim;
    uint32_t http, err, detail, status, flags, opt, t0, close_t0;
    uint32_t stage;             /* 1 init sent, 2 request sent */
    uint32_t ctx, ctx_live, req_id, is_post, seq;
    uint32_t old_ctx[4], old_n; /* contexts we closed (id + 1) */
    uint8_t *body;
    uint32_t body_len, body_cap;
    char *url, *ctype;
    uint8_t *post;
    uint32_t post_len;
    uint32_t changed;           /* something the screen should redraw for */
    uint32_t requests, signals; /* counters for the test screen */
    char apn[36];
} WosNet;

/* host.c: the state block of the current T_P_APP host, or NULL. */
WosNet *wos_net(void);

/* host.c calls these. signal: 1 = ours, swallow it. */
int wos_net_signal(WosNet *n, const uint8_t *sig, uint32_t now);
void wos_net_tick(WosNet *n, uint32_t now);
void wos_net_stop(WosNet *n);

#endif
