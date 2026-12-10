#define _GNU_SOURCE
#include <arpa/inet.h>
#include <dlfcn.h>
#include <errno.h>
#include <netdb.h>
#include <stdbool.h>
#include <string.h>
#include <sys/socket.h>

static bool in_domain(const char *name, const char *domain) {
    size_t n = strlen(name), d = strlen(domain);
    return n >= d && !strcasecmp(name + n - d, domain)
        && (n == d || name[n - d - 1] == '.');
}

int getaddrinfo(const char *name, const char *service, const struct addrinfo *hints, struct addrinfo **result) {
    int (*real)(const char *, const char *, const struct addrinfo *, struct addrinfo **) =
        dlsym(RTLD_NEXT, "getaddrinfo");
    if (name && (in_domain(name, "web-platform.test") || in_domain(name, "not-web-platform.test"))
            && !in_domain(name, "nonexistent.web-platform.test")
            && !in_domain(name, "nonexistent.not-web-platform.test")) {
        return real("127.0.0.1", service, hints, result);
    }
    if (name && !in_domain(name, "localhost")) {
        struct in_addr ipv4;
        struct in6_addr ipv6;
        if (!inet_pton(AF_INET, name, &ipv4) && !inet_pton(AF_INET6, name, &ipv6)) {
            return EAI_NONAME;
        }
    }
    return real(name, service, hints, result);
}

int connect(int fd, const struct sockaddr *address, socklen_t length) {
    int (*real)(int, const struct sockaddr *, socklen_t) = dlsym(RTLD_NEXT, "connect");
    if (address && address->sa_family == AF_INET && length >= sizeof(struct sockaddr_in)) {
        const struct sockaddr_in *ipv4 = (const struct sockaddr_in *)address;
        if ((ntohl(ipv4->sin_addr.s_addr) >> 24) != 127) {
            errno = EACCES;
            return -1;
        }
    } else if (address && address->sa_family == AF_INET6 && length >= sizeof(struct sockaddr_in6)) {
        const struct sockaddr_in6 *ipv6 = (const struct sockaddr_in6 *)address;
        if (!IN6_IS_ADDR_LOOPBACK(&ipv6->sin6_addr)) {
            errno = EACCES;
            return -1;
        }
    }
    return real(fd, address, length);
}
