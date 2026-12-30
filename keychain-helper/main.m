#include <CoreFoundation/CoreFoundation.h>
#include <Security/Security.h>
#include <sys/socket.h>
#include <sys/un.h>
#include <unistd.h>
#include <string.h>
#include <stdio.h>

static int trusted(void) {
    audit_token_t token;
    socklen_t size = sizeof(token);
    if (getsockopt(0, SOL_LOCAL, LOCAL_PEERTOKEN, &token, &size) ||
        size != sizeof(token) || token.val[5] != getppid() || token.val[1] != geteuid()) return 0;
    CFDataRef data = CFDataCreate(NULL, (void *)&token, size);
    const void *keys[] = { kSecGuestAttributeAudit }, *vals[] = { data };
    CFDictionaryRef attrs = CFDictionaryCreate(NULL, keys, vals, 1,
        &kCFTypeDictionaryKeyCallBacks, &kCFTypeDictionaryValueCallBacks);
    SecCodeRef code = NULL;
    SecRequirementRef req = NULL;
    CFStringRef rule = CFSTR("identifier \"com.meternest.desktop\" and certificate leaf = H\"" SIGNER "\"");
    return !SecCodeCopyGuestWithAttributes(NULL, attrs, 0, &code) &&
           !SecRequirementCreateWithString(rule, 0, &req) &&
           !SecCodeCheckValidity(code, kSecCSStrictValidate, req);
}
#import <Foundation/Foundation.h>

// Only the vault master record is accessible. No service, account, or secret
// comes from the caller. This process exits after one request.
static const char service[] = "MeterNest Accounts";
static const char account[] = "master-v1";

static OSStatus fetch(UInt32 *length, void **data) {
    return SecKeychainFindGenericPassword(NULL, sizeof(service)-1, service,
        sizeof(account)-1, account, length, data, NULL);
}

static int run(void) {
    if (!trusted()) return 77;
    char op;
    if (read(0, &op, 1) != 1 || (op != 'R' && op != 'C')) return 1;
    UInt32 length = 0;
    void *data = NULL;
    OSStatus rc = fetch(&length, &data);
    NSData *created = nil;
    if (rc == errSecItemNotFound && op == 'C') {
        unsigned char key[32];
        if (SecRandomCopyBytes(kSecRandomDefault, sizeof(key), key)) return 2;
        created = [[NSData dataWithBytes:key length:sizeof(key)] base64EncodedDataWithOptions:0];
        memset_s(key, sizeof(key), 0, sizeof(key));
        rc = SecKeychainAddGenericPassword(NULL, sizeof(service)-1, service,
            sizeof(account)-1, account, (UInt32)created.length, created.bytes, NULL);
        if (rc) return 3;
        rc = fetch(&length, &data);
    }
    if (rc == errSecItemNotFound) return 4;
    if (rc || !data) return 3;
    BOOL valid = length == 44 && (!created || (created.length == length &&
        memcmp(data, created.bytes, length) == 0));
    BOOL sent = valid && write(0, data, length) == length;
    SecKeychainItemFreeContent(NULL, data);
    return sent ? 0 : 5;
}

int main(void) {
    @autoreleasepool { return run(); }
}
