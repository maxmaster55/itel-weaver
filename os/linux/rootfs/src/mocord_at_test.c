// SPDX-License-Identifier: GPL-2.0-only
/* PC tests for mocord_at.h (who gets stock's AT answers): scripts/test-mocord-at.sh */
#include <stdio.h>
#include <string.h>

#include "mocord_at.h"

static int fails;

#define CHECK(c) do { if (!(c)) { printf("FAIL %s:%d: %s\n", __FILE__, __LINE__, #c); fails++; } } while (0)

static int ans(struct at_route *r, const char *s)
{
	return at_route_answer(r, s, strlen(s));
}

static void plain_answer(void)
{
	struct at_route r = AT_ROUTE_INIT;

	CHECK(at_route_free(&r));
	CHECK(ans(&r, "\r\n+CSQ: 20,0\r\n") == AT_FREE);	/* nobody asked: everyone */
	at_route_send(&r, 1, 0);
	CHECK(!at_route_free(&r));
	CHECK(ans(&r, "\r\n+CGATT: 1\r\n") == 1);
	CHECK(!at_route_free(&r));
	CHECK(ans(&r, "\r\nOK\r\n") == 1);
	CHECK(at_route_free(&r));
	CHECK(ans(&r, "\r\nOK\r\n") == AT_FREE);
	at_route_send(&r, 2, 0);
	CHECK(ans(&r, "\r\n+CME ERROR: 10\r\n") == 2);
	CHECK(at_route_free(&r));
	at_route_send(&r, 0, 0);
	CHECK(ans(&r, "OK\r\n") == 0);			/* OK at the very start */
	CHECK(at_route_free(&r));
}

/* the client gave up and closed mid-command: the late answer goes nowhere and
 * nobody else's command goes to stock until it ends */
static void orphan(void)
{
	struct at_route r = AT_ROUTE_INIT;

	at_route_send(&r, 1, 0);
	CHECK(at_route_gone(&r, 2, 100) == 0);		/* someone else left: no change */
	CHECK(r.owner == 1);
	CHECK(at_route_gone(&r, 1, 10000) == 0);
	CHECK(!at_route_free(&r));
	CHECK(ans(&r, "\r\n+CGATT: 1\r\n") == AT_ORPHAN);
	CHECK(!at_route_free(&r));
	CHECK(ans(&r, "\r\nOK\r\n") == AT_ORPHAN);	/* dropped, and the channel is free */
	CHECK(at_route_free(&r));
	CHECK(ans(&r, "\r\nRING\r\n") == AT_FREE);

	/* a new client in the same slot is not the orphan's owner */
	at_route_send(&r, 1, 0);
	at_route_gone(&r, 1, 1000);
	CHECK(ans(&r, "\r\nOK\r\n") == AT_ORPHAN);
}

/* no final result ever: freed after the give-up time, not before */
static void give_up(void)
{
	struct at_route r = AT_ROUTE_INIT;

	at_route_send(&r, 0, 1000);
	CHECK(at_route_expire(&r, 1000 + AT_GIVE_UP_MS - 1) == 0);
	CHECK(!at_route_free(&r));
	CHECK(at_route_expire(&r, 1000 + AT_GIVE_UP_MS) == 0);
	CHECK(at_route_free(&r));
	at_route_send(&r, 0, 0);
	at_route_gone(&r, 0, 5000);
	CHECK(at_route_expire(&r, AT_GIVE_UP_MS) == 0);	/* an orphan expires too */
	CHECK(at_route_free(&r));
}

/* AT+CMGS: the prompt keeps the owner; its next line is the text; the result frees */
static void sms_prompt(void)
{
	struct at_route r = AT_ROUTE_INIT;

	at_route_send(&r, 2, 0);
	CHECK(!at_route_wants_text(&r));
	CHECK(ans(&r, "\r\n> ") == 2);
	CHECK(!at_route_free(&r));			/* other clients still wait */
	CHECK(at_route_wants_text(&r));
	at_route_text(&r, 500);
	CHECK(!at_route_wants_text(&r));
	CHECK(!at_route_free(&r));
	CHECK(ans(&r, "\r\n+CMGS: 7\r\n") == 2);
	CHECK(ans(&r, "\r\nOK\r\n") == 2);
	CHECK(at_route_free(&r));

	/* prompt with no leading newline, then an error after the text */
	at_route_send(&r, 0, 0);
	CHECK(ans(&r, "> ") == 0);
	CHECK(at_route_wants_text(&r));
	at_route_text(&r, 0);
	CHECK(ans(&r, "\r\n+CMS ERROR: 304\r\n") == 0);
	CHECK(at_route_free(&r));

	/* an error instead of the prompt */
	at_route_send(&r, 0, 0);
	CHECK(ans(&r, "\r\n+CMS ERROR: 302\r\n") == 0);
	CHECK(at_route_free(&r));
	CHECK(!at_route_wants_text(&r));

	/* "> " inside an answer line is not a prompt */
	at_route_send(&r, 0, 0);
	CHECK(ans(&r, "\r\n+CPBR: 1,\"a> b\",129\r\n") == 0);
	CHECK(!at_route_wants_text(&r));
}

/* the client leaves at the prompt, or never sends its text: ESC, then a short
 * window that swallows the cancel's answer */
static void sms_prompt_abandoned(void)
{
	struct at_route r = AT_ROUTE_INIT;

	at_route_send(&r, 1, 0);
	ans(&r, "\r\n> ");
	CHECK(at_route_gone(&r, 1, 2000) == 1);
	CHECK(!at_route_free(&r));
	CHECK(!at_route_wants_text(&r));
	CHECK(ans(&r, "\r\nOK\r\n") == AT_ORPHAN);
	CHECK(at_route_free(&r));

	at_route_send(&r, 1, 0);
	ans(&r, "\r\n> ");
	CHECK(at_route_gone(&r, 1, 2000) == 1);
	CHECK(at_route_expire(&r, 2000 + AT_ESC_MS - 1) == 0);
	CHECK(!at_route_free(&r));
	CHECK(at_route_expire(&r, 2000 + AT_ESC_MS) == 0);	/* stock said nothing: free */
	CHECK(at_route_free(&r));

	at_route_send(&r, 3, 0);
	ans(&r, "\r\n> ");
	CHECK(at_route_expire(&r, AT_GIVE_UP_MS) == 1);	/* text never came */
	CHECK(!at_route_free(&r));
	CHECK(r.owner == AT_ORPHAN);
	CHECK(at_route_expire(&r, AT_GIVE_UP_MS + AT_ESC_MS) == 0);
	CHECK(at_route_free(&r));
}

/* answers in many small pieces and long ones: only the tail decides */
static void pieces(void)
{
	struct at_route r = AT_ROUTE_INIT;
	char big[300];

	at_route_send(&r, 0, 0);
	memset(big, 'x', sizeof(big) - 1);
	big[sizeof(big) - 1] = 0;
	CHECK(ans(&r, "\r\n+CMGL: 1,1,,23\r\n") == 0);
	CHECK(ans(&r, big) == 0);
	CHECK(!at_route_free(&r));
	CHECK(ans(&r, "\r\n") == 0);
	CHECK(ans(&r, "O") == 0);
	CHECK(!at_route_free(&r));
	CHECK(ans(&r, "K\r") == 0);
	CHECK(at_route_free(&r));
}

int main(void)
{
	plain_answer();
	orphan();
	give_up();
	sms_prompt();
	sms_prompt_abandoned();
	pieces();
	printf("%s\n", fails ? "mocord_at: FAILED" : "mocord_at: all passed");
	return fails != 0;
}
