/* Redirect name lookups inside a compatibility layer process, from the Linux side.
 *
 * tools/dnshook does this job as a Windows DLL by rewriting the import tables
 * of every loaded module. That reaches everything a game resolves through its
 * own imports, and it misses anything resolved from inside a Windows library
 * that does not go through an import table this process can see. PES 2013 is
 * that case: pes2013.exe imports no ws2_32 at all - its networking is
 * WinINet, WinHTTP and IpHlpApi - and one lookup of the lobby gate escaped
 * the hook, reached the real resolver, and took twenty seconds to fail. The
 * game then showed its "service unavailable" notice without ever dialling the
 * gate, which looked for a long time like a protocol problem and was not one.
 *
 * Two layers need covering, because the compatibility layer does not send every lookup through
 * one. getaddrinfo and gethostbyname catch what goes through the C library.
 * the compatibility layer's dnsapi does not: it calls the resolver directly through res_nquery,
 * which is how a query for a name this file names still reached the network
 * and still took twenty seconds to fail with the getaddrinfo override already
 * in place. So res_query and its relatives are answered here too, by writing
 * a one-record response rather than by delegating. Build 32-bit or 64-bit to
 * match the 32-bit program loader the title runs under; see build.sh.
 *
 * Rules come from a file named by PES_DNSSHIM_HOSTS, one "hostname address"
 * pair per line, '#' starting a comment. A hostname of '*' matches anything
 * not matched earlier, which is how to fail every remaining lookup fast rather
 * than wait out a resolver timeout for a name that has not existed in years.
 * PES_DNSSHIM_LOG names a file that records every lookup, matched or not,
 * because a lookup nobody knew the game made is the thing this exists to find.
 */
#define _GNU_SOURCE
#include <arpa/inet.h>
#include <arpa/nameser.h>
#include <dlfcn.h>
#include <netdb.h>
#include <resolv.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <strings.h>
#include <unistd.h>

#define MAX_RULES 64

struct rule {
    char host[256];
    char addr[64];
};

static struct rule rules[MAX_RULES];
static int rule_count;
static int loaded;
static const char *log_path;

static void load_rules(void)
{
    if (loaded)
        return;
    loaded = 1;
    log_path = getenv("PES_DNSSHIM_LOG");

    const char *path = getenv("PES_DNSSHIM_HOSTS");
    if (!path)
        return;
    FILE *f = fopen(path, "r");
    if (!f)
        return;
    char line[512];
    while (rule_count < MAX_RULES && fgets(line, sizeof line, f)) {
        char *hash = strchr(line, '#');
        if (hash)
            *hash = '\0';
        char host[256], addr[64];
        if (sscanf(line, "%255s %63s", host, addr) != 2)
            continue;
        snprintf(rules[rule_count].host, sizeof rules[rule_count].host, "%s", host);
        snprintf(rules[rule_count].addr, sizeof rules[rule_count].addr, "%s", addr);
        rule_count++;
    }
    fclose(f);
}

static void note(const char *what, const char *host, const char *result)
{
    if (!log_path)
        return;
    FILE *f = fopen(log_path, "a");
    if (!f)
        return;
    fprintf(f, "[%d] %s %s -> %s\n", (int)getpid(), what, host, result);
    fclose(f);
}

/* The address to answer with, or NULL to let the real resolver handle it. */
static const char *replacement(const char *host)
{
    load_rules();
    if (!host)
        return NULL;
    for (int i = 0; i < rule_count; i++) {
        if (!strcmp(rules[i].host, "*") || !strcasecmp(rules[i].host, host))
            return rules[i].addr;
    }
    return NULL;
}

int getaddrinfo(const char *node, const char *service,
                const struct addrinfo *hints, struct addrinfo **res)
{
    static int (*real)(const char *, const char *, const struct addrinfo *,
                       struct addrinfo **);
    if (!real)
        real = dlsym(RTLD_NEXT, "getaddrinfo");

    const char *to = replacement(node);
    note("getaddrinfo", node ? node : "(null)", to ? to : "(real)");
    /* Substituting the name rather than building an addrinfo by hand keeps
     * every flag, family and socket type the caller asked for, which is what
     * a caller that then connects on the result depends on. */
    return real(to ? to : node, service, hints, res);
}

struct hostent *gethostbyname(const char *name)
{
    static struct hostent *(*real)(const char *);
    if (!real)
        real = dlsym(RTLD_NEXT, "gethostbyname");

    const char *to = replacement(name);
    note("gethostbyname", name ? name : "(null)", to ? to : "(real)");
    return real(to ? to : name);
}

struct hostent *gethostbyname2(const char *name, int af)
{
    static struct hostent *(*real)(const char *, int);
    if (!real)
        real = dlsym(RTLD_NEXT, "gethostbyname2");

    const char *to = replacement(name);
    note("gethostbyname2", name ? name : "(null)", to ? to : "(real)");
    return real(to ? to : name, af);
}


/* The reentrant form, which is the one that matters: the compatibility layer's ws2_32 resolves
 * every Windows name lookup through gethostbyname_r, not through getaddrinfo
 * or the plain gethostbyname. Overriding those two and not this one left the
 * lookup that mattered still going to the network. */
int gethostbyname_r(const char *name, struct hostent *ret, char *buf,
                    size_t buflen, struct hostent **result, int *h_errnop)
{
    static int (*real)(const char *, struct hostent *, char *, size_t,
                       struct hostent **, int *);
    if (!real)
        real = dlsym(RTLD_NEXT, "gethostbyname_r");

    const char *to = replacement(name);
    note("gethostbyname_r", name ? name : "(null)", to ? to : "(real)");
    return real(to ? to : name, ret, buf, buflen, result, h_errnop);
}

int gethostbyname2_r(const char *name, int af, struct hostent *ret, char *buf,
                     size_t buflen, struct hostent **result, int *h_errnop)
{
    static int (*real)(const char *, int, struct hostent *, char *, size_t,
                       struct hostent **, int *);
    if (!real)
        real = dlsym(RTLD_NEXT, "gethostbyname2_r");

    const char *to = replacement(name);
    note("gethostbyname2_r", name ? name : "(null)", to ? to : "(real)");
    return real(to ? to : name, af, ret, buf, buflen, result, h_errnop);
}

/* ---- the resolver layer, which the compatibility layer's dnsapi uses directly ---- */

/* Encode "a.b.c" as the length-prefixed labels a DNS message carries.
 * Returns the number of bytes written, or 0 if the name does not fit. */
static int encode_name(const char *host, unsigned char *out, int max)
{
    int written = 0;
    const char *at = host;
    while (*at) {
        const char *dot = strchr(at, '.');
        int len = dot ? (int)(dot - at) : (int)strlen(at);
        if (len <= 0 || len > 63 || written + len + 1 >= max)
            return 0;
        out[written++] = (unsigned char)len;
        memcpy(out + written, at, len);
        written += len;
        at = dot ? dot + 1 : at + len;
    }
    if (written + 1 > max)
        return 0;
    out[written++] = 0;
    return written;
}

/* Build the response the compatibility layer's dnsapi would have received from a server that
 * still had these names. Only A records are answered; anything else is told
 * the name does not exist, because a caller left waiting on AAAA costs the
 * same timeout this whole file exists to remove. */
static int synth_answer(const char *dname, int type, const char *addr,
                        unsigned char *answer, int anslen)
{
    unsigned char name[256];
    int namelen = encode_name(dname, name, sizeof name);
    if (!namelen)
        return -1;

    struct in_addr ip;
    int have_a = (type == ns_t_a) && inet_aton(addr, &ip);
    int total = 12 + namelen + 4 + (have_a ? 16 : 0);
    if (total > anslen)
        return -1;

    unsigned char *p = answer;
    memset(p, 0, 12);
    p[2] = 0x81;                       /* response, recursion desired */
    p[3] = have_a ? 0x80 : 0x83;       /* recursion available; NXDOMAIN if not */
    p[5] = 1;                          /* one question */
    p[7] = have_a ? 1 : 0;             /* one answer, or none */
    p += 12;

    memcpy(p, name, namelen);
    p += namelen;
    p[0] = 0; p[1] = (unsigned char)type;
    p[2] = 0; p[3] = ns_c_in;
    p += 4;

    if (have_a) {
        p[0] = 0xc0; p[1] = 0x0c;      /* the question's name */
        p[2] = 0; p[3] = ns_t_a;
        p[4] = 0; p[5] = ns_c_in;
        p[6] = 0; p[7] = 0; p[8] = 0; p[9] = 60;
        p[10] = 0; p[11] = 4;
        memcpy(p + 12, &ip.s_addr, 4);
        p += 16;
    }
    return (int)(p - answer);
}

static int resolver_call(const char *what, const char *dname, int type,
                         unsigned char *answer, int anslen)
{
    const char *to = replacement(dname);
    note(what, dname ? dname : "(null)", to ? to : "(real)");
    if (!to)
        return -2;
    return synth_answer(dname, type, to, answer, anslen);
}

int res_nquery(res_state statep, const char *dname, int class, int type,
               unsigned char *answer, int anslen)
{
    static int (*real)(res_state, const char *, int, int, unsigned char *, int);
    if (!real)
        real = dlsym(RTLD_NEXT, "res_nquery");
    int r = resolver_call("res_nquery", dname, type, answer, anslen);
    return r == -2 ? real(statep, dname, class, type, answer, anslen) : r;
}

int res_nsearch(res_state statep, const char *dname, int class, int type,
                unsigned char *answer, int anslen)
{
    static int (*real)(res_state, const char *, int, int, unsigned char *, int);
    if (!real)
        real = dlsym(RTLD_NEXT, "res_nsearch");
    int r = resolver_call("res_nsearch", dname, type, answer, anslen);
    return r == -2 ? real(statep, dname, class, type, answer, anslen) : r;
}

int res_query(const char *dname, int class, int type,
              unsigned char *answer, int anslen)
{
    static int (*real)(const char *, int, int, unsigned char *, int);
    if (!real)
        real = dlsym(RTLD_NEXT, "res_query");
    int r = resolver_call("res_query", dname, type, answer, anslen);
    return r == -2 ? real(dname, class, type, answer, anslen) : r;
}

int res_search(const char *dname, int class, int type,
               unsigned char *answer, int anslen)
{
    static int (*real)(const char *, int, int, unsigned char *, int);
    if (!real)
        real = dlsym(RTLD_NEXT, "res_search");
    int r = resolver_call("res_search", dname, type, answer, anslen);
    return r == -2 ? real(dname, class, type, answer, anslen) : r;
}

/* glibc exports the underscored names as the real symbols and the plain ones
 * as aliases, so a caller bound to either has to land here. */
int __res_nquery(res_state, const char *, int, int, unsigned char *, int)
    __attribute__((alias("res_nquery")));
int __res_nsearch(res_state, const char *, int, int, unsigned char *, int)
    __attribute__((alias("res_nsearch")));
int __res_query(const char *, int, int, unsigned char *, int)
    __attribute__((alias("res_query")));
int __res_search(const char *, int, int, unsigned char *, int)
    __attribute__((alias("res_search")));
