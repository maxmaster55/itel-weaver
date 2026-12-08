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

/* line-anchored final result codes: every valid code matches, and substrings
 * inside SMS bodies / phonebook entries / long lines never corrupt ownership */
static void result_anchoring(void)
{
	struct at_route r = AT_ROUTE_INIT;
	char long_false[160], long_cme[160];

	/* direct at_result() positive cases */
	CHECK(at_result("OK\r"));
	CHECK(at_result("OK\n"));
	CHECK(at_result("\r\nOK\r\n"));
	CHECK(at_result("\r\nERROR\r\n"));
	CHECK(at_result("\r\n+CME ERROR: 10\r\n"));
	CHECK(at_result("\r\n+CME ERROR: SIM not inserted\r\n"));
	CHECK(at_result("\r\n+CMS ERROR: 304\r\n"));
	CHECK(at_result("\r\nBUSY\r\n"));
	CHECK(at_result("\r\nNO CARRIER\r\n"));
	CHECK(at_result("\r\nNO ANSWER\r\n"));
	CHECK(at_result("\r\nNO DIALTONE\r\n"));
	CHECK(at_result("\r\nCONNECT\r\n"));
	CHECK(at_result("\r\nCONNECT 115200\r\n"));
	CHECK(at_result("foo\r\nBUSY\r\n"));

	/* direct at_result() negative cases (substrings, missing terminator, extra text) */
	CHECK(!at_result("OK"));
	CHECK(!at_result("ERROR"));
	CHECK(!at_result("+CME ERROR: 10"));
	CHECK(!at_result("OKAY\r\n"));
	CHECK(!at_result("LOOK\r\n"));
	CHECK(!at_result(" OK\r\n"));
	CHECK(!at_result("OK \r\n"));
	CHECK(!at_result("There was an ERROR\r\n"));
	CHECK(!at_result("ERROR: details\r\n"));
	CHECK(!at_result("SYSTEM ERROR\r\n"));
	CHECK(!at_result("I am BUSY right now\r\n"));
	CHECK(!at_result("BUSYBODY\r\n"));
	CHECK(!at_result("NO CARRIER SIGNAL\r\n"));
	CHECK(!at_result("MY NO CARRIER\r\n"));
	CHECK(!at_result("NO ANSWER YET\r\n"));
	CHECK(!at_result("NO DIALTONE HERE\r\n"));
	CHECK(!at_result("DISCONNECT\r\n"));
	CHECK(!at_result("PLEASE CONNECT\r\n"));
	CHECK(!at_result("CONNECT TO WIFI\r\n"));
	CHECK(!at_result("CONNECTING\r\n"));
	CHECK(!at_result("SMS says +CME ERROR: 10\r\n"));
	CHECK(!at_result("SMS says +CMS ERROR: 304\r\n"));

	/* SMS body with ERROR / BUSY / NO CARRIER / CONNECT does not free channel */
	at_route_send(&r, 1, 0);
	CHECK(ans(&r, "\r\n+CMGR: \"REC READ\",\"+201029914996\",,\"26/11/23,12:00:00+08\"\r\n") == 1);
	CHECK(!at_route_free(&r));
	CHECK(ans(&r, "Sorry, BUSY now! Got ERROR, NO CARRIER, NO ANSWER, NO DIALTONE.\r\n") == 1);
	CHECK(!at_route_free(&r));
	CHECK(ans(&r, "Try to CONNECT later or see +CME ERROR: 5 and +CMS ERROR: 1\r\n") == 1);
	CHECK(!at_route_free(&r));
	CHECK(ans(&r, "+CPBR: 1,\"123\",129,\"BUSY BOB\"\r\n") == 1);
	CHECK(!at_route_free(&r));
	CHECK(ans(&r, "\r\nOK\r\n") == 1);
	CHECK(at_route_free(&r));

	/* long line overflowing tail buffer and ending in ERROR/OK must not false-match */
	memset(long_false, 'a', 120);
	memcpy(long_false + 120, "ERROR\r\n", 8);
	at_route_send(&r, 2, 0);
	CHECK(ans(&r, long_false) == 2);
	CHECK(!at_route_free(&r));
	memcpy(long_false + 120, "OK\r\n", 5);
	CHECK(ans(&r, long_false) == 2);
	CHECK(!at_route_free(&r));
	CHECK(ans(&r, "\r\nOK\r\n") == 2);
	CHECK(at_route_free(&r));

	/* long +CME ERROR: exceeding tail buffer still matches on line terminator */
	memcpy(long_cme, "+CME ERROR: ", 12);
	memset(long_cme + 12, 'e', 130);
	memcpy(long_cme + 142, "\r\n", 3);
	at_route_send(&r, 0, 0);
	CHECK(ans(&r, long_cme) == 0);
	CHECK(at_route_free(&r));

	/* split chunks across +CME ERROR: stay owned until CR/LF */
	at_route_send(&r, 3, 0);
	CHECK(ans(&r, "\r\n+CME ") == 3);
	CHECK(!at_route_free(&r));
	CHECK(ans(&r, "ERROR:") == 3);
	CHECK(!at_route_free(&r));
	CHECK(ans(&r, " 30") == 3);
	CHECK(!at_route_free(&r));
	CHECK(ans(&r, "\r\n") == 3);
	CHECK(at_route_free(&r));

	/* all other final result codes end ownership when on their own line */
	const char *const codes[] = {
		"\r\nERROR\r\n", "\r\nBUSY\r\n", "\r\nNO CARRIER\r\n",
		"\r\nNO ANSWER\r\n", "\r\nNO DIALTONE\r\n", "\r\nCONNECT\r\n",
		"\r\nCONNECT 9600\r\n", "\r\n+CMS ERROR: 500\r\n"
	};
	for (unsigned i = 0; i < sizeof(codes) / sizeof(codes[0]); i++) {
		at_route_send(&r, 1, 0);
		CHECK(ans(&r, codes[i]) == 1);
		CHECK(at_route_free(&r));
	}

	/* embedded NUL bytes must not spoof anchored codes */
	at_route_send(&r, 0, 0);
	CHECK(at_route_answer(&r, "\0OK\r\n", 5) == 0);
	CHECK(!at_route_free(&r));
	CHECK(at_route_answer(&r, "\0+CME ERROR: 1\r\n", 16) == 0);
	CHECK(!at_route_free(&r));
	CHECK(ans(&r, "OK\r\n") == 0);
	CHECK(at_route_free(&r));

	/* split SMS prompt and non-prompt lines starting with "> " */
	at_route_send(&r, 2, 0);
	CHECK(ans(&r, "\r\n>") == 2);
	CHECK(!at_route_wants_text(&r));
	CHECK(ans(&r, " ") == 2);
	CHECK(at_route_wants_text(&r));
	at_route_text(&r, 100);
	CHECK(ans(&r, "> quoted text\r\n") == 2);
	CHECK(!at_route_wants_text(&r));
	CHECK(ans(&r, "OK\r\n") == 2);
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
	result_anchoring();
	printf("%s\n", fails ? "mocord_at: FAILED" : "mocord_at: all passed");
	return fails != 0;
}
