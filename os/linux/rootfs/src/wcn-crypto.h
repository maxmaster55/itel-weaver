// SPDX-License-Identifier: GPL-2.0-only
/*
 * The little crypto the WPA2-PSK 4-way handshake needs (IEEE 802.11-2016
 * 12.7): SHA-1, HMAC-SHA1, PBKDF2 (passphrase -> PMK), the 802.11 PRF
 * (PMK -> PTK) and AES-128 key unwrap (RFC 3394, the GTK in message 3).
 * Small and slow on purpose: it runs a few times per connection.
 */
#ifndef WCN_CRYPTO_H
#define WCN_CRYPTO_H

#include <stdint.h>
#include <string.h>

/* ---- SHA-1 ---- */

struct sha1 {
	uint32_t h[5];
	uint64_t len;
	uint8_t buf[64];
	unsigned n;
};

static uint32_t rol32(uint32_t x, int s) { return x << s | x >> (32 - s); }

static void sha1_block(struct sha1 *c, const uint8_t *p)
{
	uint32_t w[80], a, b, d, e, f, k, t, cc;
	int i;

	for (i = 0; i < 16; i++)
		w[i] = (uint32_t)p[4 * i] << 24 | p[4 * i + 1] << 16 | p[4 * i + 2] << 8 | p[4 * i + 3];
	for (; i < 80; i++)
		w[i] = rol32(w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16], 1);
	a = c->h[0]; b = c->h[1]; cc = c->h[2]; d = c->h[3]; e = c->h[4];
	for (i = 0; i < 80; i++) {
		if (i < 20) { f = (b & cc) | (~b & d); k = 0x5a827999; }
		else if (i < 40) { f = b ^ cc ^ d; k = 0x6ed9eba1; }
		else if (i < 60) { f = (b & cc) | (b & d) | (cc & d); k = 0x8f1bbcdc; }
		else { f = b ^ cc ^ d; k = 0xca62c1d6; }
		t = rol32(a, 5) + f + e + k + w[i];
		e = d; d = cc; cc = rol32(b, 30); b = a; a = t;
	}
	c->h[0] += a; c->h[1] += b; c->h[2] += cc; c->h[3] += d; c->h[4] += e;
}

static void sha1_init(struct sha1 *c)
{
	static const uint32_t iv[5] = { 0x67452301, 0xefcdab89, 0x98badcfe, 0x10325476, 0xc3d2e1f0 };

	memcpy(c->h, iv, sizeof(iv));
	c->len = 0;
	c->n = 0;
}

static void sha1_add(struct sha1 *c, const void *data, size_t len)
{
	const uint8_t *p = data;

	c->len += len;
	while (len) {
		unsigned m = 64 - c->n < len ? 64 - c->n : len;

		memcpy(c->buf + c->n, p, m);
		c->n += m;
		p += m;
		len -= m;
		if (c->n == 64) {
			sha1_block(c, c->buf);
			c->n = 0;
		}
	}
}

static void sha1_end(struct sha1 *c, uint8_t out[20])
{
	uint64_t bits = c->len * 8;
	uint8_t pad = 0x80, z = 0, l[8];
	int i;

	sha1_add(c, &pad, 1);
	while (c->n != 56)
		sha1_add(c, &z, 1);
	for (i = 0; i < 8; i++)
		l[i] = bits >> (56 - 8 * i);
	sha1_add(c, l, 8);
	for (i = 0; i < 20; i++)
		out[i] = c->h[i / 4] >> (24 - 8 * (i % 4));
}

/* ---- HMAC-SHA1 (several data parts) ---- */

static void hmac_sha1_v(const uint8_t *key, size_t klen, int parts, const uint8_t **d, const size_t *dl,
			uint8_t out[20])
{
	uint8_t k[64], pad[64], ih[20];
	struct sha1 c;
	int i;

	memset(k, 0, sizeof(k));
	if (klen > 64) {
		sha1_init(&c);
		sha1_add(&c, key, klen);
		sha1_end(&c, k);
	} else {
		memcpy(k, key, klen);
	}
	for (i = 0; i < 64; i++)
		pad[i] = k[i] ^ 0x36;
	sha1_init(&c);
	sha1_add(&c, pad, 64);
	for (i = 0; i < parts; i++)
		sha1_add(&c, d[i], dl[i]);
	sha1_end(&c, ih);
	for (i = 0; i < 64; i++)
		pad[i] = k[i] ^ 0x5c;
	sha1_init(&c);
	sha1_add(&c, pad, 64);
	sha1_add(&c, ih, 20);
	sha1_end(&c, out);
}

static void hmac_sha1(const uint8_t *key, size_t klen, const uint8_t *d, size_t dl, uint8_t out[20])
{
	hmac_sha1_v(key, klen, 1, &d, &dl, out);
}

/* PBKDF2-HMAC-SHA1, 4096 rounds, 32 bytes: the WPA PMK from passphrase + SSID */
static void wpa_pmk(const char *pass, const uint8_t *ssid, size_t slen, uint8_t pmk[32])
{
	size_t pl = strlen(pass);
	int blk, i, j;

	for (blk = 1; blk <= 2; blk++) {
		uint8_t cnt[4] = { 0, 0, 0, (uint8_t)blk }, u[20], t[20];
		const uint8_t *d[2] = { ssid, cnt };
		size_t dl[2] = { slen, 4 };

		hmac_sha1_v((const uint8_t *)pass, pl, 2, d, dl, u);
		memcpy(t, u, 20);
		for (i = 1; i < 4096; i++) {
			hmac_sha1((const uint8_t *)pass, pl, u, 20, u);
			for (j = 0; j < 20; j++)
				t[j] ^= u[j];
		}
		memcpy(pmk + (blk - 1) * 20, t, blk == 1 ? 20 : 12);
	}
}

/* the 802.11 PRF (SHA-1): out = HMAC(key, label 0 data i) for i = 0, 1, ... */
static void prf_sha1(const uint8_t *key, size_t klen, const char *label, const uint8_t *data, size_t dlen,
		     uint8_t *out, size_t olen)
{
	uint8_t i = 0, zero = 0, h[20];
	size_t pos = 0;

	while (pos < olen) {
		const uint8_t *d[4] = { (const uint8_t *)label, &zero, data, &i };
		size_t dl[4] = { strlen(label), 1, dlen, 1 };
		size_t n = olen - pos < 20 ? olen - pos : 20;

		hmac_sha1_v(key, klen, 4, d, dl, h);
		memcpy(out + pos, h, n);
		pos += n;
		i++;
	}
}

/* ---- AES-128 (decrypt only is needed for the key unwrap) ---- */

static const uint8_t aes_sbox[256] = {
	0x63,0x7c,0x77,0x7b,0xf2,0x6b,0x6f,0xc5,0x30,0x01,0x67,0x2b,0xfe,0xd7,0xab,0x76,
	0xca,0x82,0xc9,0x7d,0xfa,0x59,0x47,0xf0,0xad,0xd4,0xa2,0xaf,0x9c,0xa4,0x72,0xc0,
	0xb7,0xfd,0x93,0x26,0x36,0x3f,0xf7,0xcc,0x34,0xa5,0xe5,0xf1,0x71,0xd8,0x31,0x15,
	0x04,0xc7,0x23,0xc3,0x18,0x96,0x05,0x9a,0x07,0x12,0x80,0xe2,0xeb,0x27,0xb2,0x75,
	0x09,0x83,0x2c,0x1a,0x1b,0x6e,0x5a,0xa0,0x52,0x3b,0xd6,0xb3,0x29,0xe3,0x2f,0x84,
	0x53,0xd1,0x00,0xed,0x20,0xfc,0xb1,0x5b,0x6a,0xcb,0xbe,0x39,0x4a,0x4c,0x58,0xcf,
	0xd0,0xef,0xaa,0xfb,0x43,0x4d,0x33,0x85,0x45,0xf9,0x02,0x7f,0x50,0x3c,0x9f,0xa8,
	0x51,0xa3,0x40,0x8f,0x92,0x9d,0x38,0xf5,0xbc,0xb6,0xda,0x21,0x10,0xff,0xf3,0xd2,
	0xcd,0x0c,0x13,0xec,0x5f,0x97,0x44,0x17,0xc4,0xa7,0x7e,0x3d,0x64,0x5d,0x19,0x73,
	0x60,0x81,0x4f,0xdc,0x22,0x2a,0x90,0x88,0x46,0xee,0xb8,0x14,0xde,0x5e,0x0b,0xdb,
	0xe0,0x32,0x3a,0x0a,0x49,0x06,0x24,0x5c,0xc2,0xd3,0xac,0x62,0x91,0x95,0xe4,0x79,
	0xe7,0xc8,0x37,0x6d,0x8d,0xd5,0x4e,0xa9,0x6c,0x56,0xf4,0xea,0x65,0x7a,0xae,0x08,
	0xba,0x78,0x25,0x2e,0x1c,0xa6,0xb4,0xc6,0xe8,0xdd,0x74,0x1f,0x4b,0xbd,0x8b,0x8a,
	0x70,0x3e,0xb5,0x66,0x48,0x03,0xf6,0x0e,0x61,0x35,0x57,0xb9,0x86,0xc1,0x1d,0x9e,
	0xe1,0xf8,0x98,0x11,0x69,0xd9,0x8e,0x94,0x9b,0x1e,0x87,0xe9,0xce,0x55,0x28,0xdf,
	0x8c,0xa1,0x89,0x0d,0xbf,0xe6,0x42,0x68,0x41,0x99,0x2d,0x0f,0xb0,0x54,0xbb,0x16,
};

static uint8_t xt(uint8_t x) { return (uint8_t)(x << 1 ^ (x & 0x80 ? 0x1b : 0)); }

static uint8_t gmul(uint8_t a, uint8_t b)
{
	uint8_t r = 0;

	while (b) {
		if (b & 1)
			r ^= a;
		a = xt(a);
		b >>= 1;
	}
	return r;
}

static void aes128_expand(const uint8_t key[16], uint8_t rk[176])
{
	uint8_t rcon = 1;
	int i;

	memcpy(rk, key, 16);
	for (i = 16; i < 176; i += 4) {
		uint8_t t[4];

		memcpy(t, rk + i - 4, 4);
		if (i % 16 == 0) {
			uint8_t u = t[0];

			t[0] = aes_sbox[t[1]] ^ rcon;
			t[1] = aes_sbox[t[2]];
			t[2] = aes_sbox[t[3]];
			t[3] = aes_sbox[u];
			rcon = xt(rcon);
		}
		rk[i] = rk[i - 16] ^ t[0];
		rk[i + 1] = rk[i - 15] ^ t[1];
		rk[i + 2] = rk[i - 14] ^ t[2];
		rk[i + 3] = rk[i - 13] ^ t[3];
	}
}

static void aes128_decrypt(const uint8_t rk[176], uint8_t b[16])
{
	uint8_t inv[256], t[16];
	int r, i, c;

	for (i = 0; i < 256; i++)
		inv[aes_sbox[i]] = i;
	for (i = 0; i < 16; i++)
		b[i] ^= rk[160 + i];
	for (r = 9; r >= 0; r--) {
		/* inverse shift rows + inverse sub bytes */
		for (c = 0; c < 4; c++)
			for (i = 0; i < 4; i++)
				t[4 * ((c + i) % 4) + i] = inv[b[4 * c + i]];
		for (i = 0; i < 16; i++)
			b[i] = t[i] ^ rk[16 * r + i];
		if (r == 0)
			break;
		for (c = 0; c < 4; c++) {
			uint8_t *s = b + 4 * c, a0 = s[0], a1 = s[1], a2 = s[2], a3 = s[3];

			s[0] = gmul(a0, 14) ^ gmul(a1, 11) ^ gmul(a2, 13) ^ gmul(a3, 9);
			s[1] = gmul(a0, 9) ^ gmul(a1, 14) ^ gmul(a2, 11) ^ gmul(a3, 13);
			s[2] = gmul(a0, 13) ^ gmul(a1, 9) ^ gmul(a2, 14) ^ gmul(a3, 11);
			s[3] = gmul(a0, 11) ^ gmul(a1, 13) ^ gmul(a2, 9) ^ gmul(a3, 14);
		}
	}
}

/* RFC 3394 unwrap: in = n+1 blocks of 8 bytes, out = n blocks. 0 = ok */
static int aes_unwrap(const uint8_t kek[16], const uint8_t *in, size_t len, uint8_t *out)
{
	uint8_t rk[176], a[8], b[16];
	size_t n = len / 8 - 1, i;
	int j, k;

	if (len % 8 || len < 24)
		return -1;
	aes128_expand(kek, rk);
	memcpy(a, in, 8);
	memcpy(out, in + 8, len - 8);
	for (j = 5; j >= 0; j--) {
		for (i = n; i >= 1; i--) {
			uint64_t t = (uint64_t)n * j + i;

			memcpy(b, a, 8);
			for (k = 0; k < 8; k++)
				b[7 - k] ^= (uint8_t)(t >> (8 * k));
			memcpy(b + 8, out + 8 * (i - 1), 8);
			aes128_decrypt(rk, b);
			memcpy(a, b, 8);
			memcpy(out + 8 * (i - 1), b + 8, 8);
		}
	}
	for (k = 0; k < 8; k++)
		if (a[k] != 0xa6)
			return -1;
	return 0;
}

#endif
