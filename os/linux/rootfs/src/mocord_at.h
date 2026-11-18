/* SPDX-License-Identifier: GPL-2.0-only */
/*
 * Who gets stock's AT answers. Included by mocord.c (serve_entry, h_mux_write);
 * pure logic, no I/O, so os/linux/rootfs/src/mocord_at_test.c checks it on the PC
 * (scripts/test-mocord-at.sh).
 *
 * Stock has one AT channel here, so one command is in flight at a time. Its
 * answer goes to the client that sent it until the final result code. Two
 * cases need more than "owner or nobody":
 *
 *  - The owner disconnects mid-command (atc -t 10 gave up). The slot becomes
 *    an orphan: the rest of that answer is dropped, and no other command goes
 *    to stock until its final result arrives (or the give-up time passes).
 *    Freeing the channel at once let the next client's command run while
 *    stock still answered the old one, so the late answer ended that command
 *    (a stray OK) or went to every client.
 *  - The SMS text prompt "> " (AT+CMGS, AT+CMGW) is not the end: the owner
 *    keeps the channel, its next line is the message text, and only the
 *    result after the text frees it. A client that leaves (or times out) at
 *    the prompt gets the input cancelled with ESC, so stock does not take
 *    another client's command for SMS text.
 */
#define AT_FREE		(-1)	/* no command in flight */
#define AT_ORPHAN	(-2)	/* the sender is gone: drop the rest of the answer */
#define AT_GIVE_UP_MS	60000	/* no final result by then: free the channel */
#define AT_ESC_MS	2000	/* after an ESC: swallow its answer this long */

struct at_route {
	int owner;		/* client index, AT_FREE or AT_ORPHAN */
	int prompt;		/* stock sent "> ": the owner's next line is SMS text */
	long until;		/* give-up time (ms, the caller's clock) */
	char tail[64];		/* end of the answer so far */
};

#define AT_ROUTE_INIT { AT_FREE, 0, 0, "" }

/* final result code at the end of an answer (the SMS prompt is not one) */
static int at_result(const char *t)
{
	static const char *const fin[] = { "\nOK\r", "ERROR", "NO CARRIER", "BUSY", "NO ANSWER",
					   "NO DIALTONE", "CONNECT" };

	if (!strncmp(t, "OK\r", 3))
		return 1;
	for (unsigned i = 0; i < sizeof(fin) / sizeof(fin[0]); i++)
		if (strstr(t, fin[i]))
			return 1;
	return 0;
}

/* the SMS text prompt, "> " at the start of a line */
static int at_is_prompt(const char *t)
{
	return !strncmp(t, "> ", 2) || strstr(t, "\n> ") != NULL;
}

/* a command line from client i goes to stock now */
static void at_route_send(struct at_route *r, int i, long now)
{
	r->owner = i;
	r->prompt = 0;
	r->tail[0] = 0;
	r->until = now + AT_GIVE_UP_MS;
}

/* the owner's line after the prompt (the SMS text) goes to stock now */
static void at_route_text(struct at_route *r, long now)
{
	r->prompt = 0;
	r->tail[0] = 0;
	r->until = now + AT_GIVE_UP_MS;
}

/* is the owner's next line the SMS text? */
static int at_route_wants_text(const struct at_route *r)
{
	return r->owner >= 0 && r->prompt;
}

/* may the next waiting command go to stock? */
static int at_route_free(const struct at_route *r)
{
	return r->owner == AT_FREE;
}

/*
 * An answer chunk on the AT link. Returns the client it belongs to (>= 0),
 * AT_ORPHAN (drop it) or AT_FREE (nobody waits: send it to every client).
 */
static int at_route_answer(struct at_route *r, const void *p, size_t len)
{
	size_t t = strlen(r->tail), n = len < sizeof(r->tail) - 1 ? len : sizeof(r->tail) - 1;
	int to = r->owner;

	if (to == AT_FREE)
		return AT_FREE;
	if (t + n >= sizeof(r->tail)) {
		size_t keep = sizeof(r->tail) - 1 - n;

		memmove(r->tail, r->tail + t - keep, keep);
		t = keep;
	}
	memcpy(r->tail + t, (const char *)p + len - n, n);
	r->tail[t + n] = 0;
	if (at_result(r->tail)) {
		r->owner = AT_FREE;
		r->prompt = 0;
	} else if (at_is_prompt(r->tail)) {
		r->prompt = 1;
	}
	return to;
}

/* stock wants SMS text that will never come: cancel it (the caller sends ESC) */
static void at_route_cancel(struct at_route *r, long now)
{
	r->owner = AT_ORPHAN;
	r->prompt = 0;
	r->tail[0] = 0;
	r->until = now + AT_ESC_MS;
}

/* client i closed. Returns 1 when the caller must send ESC (it left at the prompt). */
static int at_route_gone(struct at_route *r, int i, long now)
{
	if (r->owner != i)
		return 0;
	if (r->prompt) {
		at_route_cancel(r, now);
		return 1;
	}
	r->owner = AT_ORPHAN;
	return 0;
}

/*
 * Called every pass: no final result by the give-up time frees the channel.
 * Returns 1 when the caller must send ESC (stock still waits for SMS text);
 * the channel then stays closed for AT_ESC_MS while the cancel is answered.
 */
static int at_route_expire(struct at_route *r, long now)
{
	if (r->owner == AT_FREE || now < r->until)
		return 0;
	if (r->prompt) {
		at_route_cancel(r, now);
		return 1;
	}
	r->owner = AT_FREE;
	return 0;
}
