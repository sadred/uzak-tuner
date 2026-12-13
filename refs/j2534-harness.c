/**********************************************************************************************
 * j2534-harness.c — Uzak Tuner `PassThru_Remote_x64.dll` için J2534 ABI testi.
 *
 * ODIS/Xentry'in yaptığını taklit eder: LoadLibrary + GetProcAddress + tipli çağrılar.
 * ISO15765 kanalı açar, UDS isteği yazar, yanıtı okur, VBATT IOCTL'ini sınar.
 **********************************************************************************************/

#include <windows.h>
#include <stdio.h>
#include <string.h>

typedef unsigned long ULONG_I; /* J2534: 32-bit */

#define DATA_LEN 4128

typedef struct {
    ULONG_I ProtocolID;
    ULONG_I RxStatus;
    ULONG_I TxFlags;
    ULONG_I Timestamp;
    ULONG_I DataSize;
    ULONG_I ExtraDataIndex;
    unsigned char Data[DATA_LEN];
} PASSTHRU_MSG;

typedef long(__stdcall *fnOpen)(void *, ULONG_I *);
typedef long(__stdcall *fnClose)(ULONG_I);
typedef long(__stdcall *fnConnect)(ULONG_I, ULONG_I, ULONG_I, ULONG_I, ULONG_I *);
typedef long(__stdcall *fnDisconnect)(ULONG_I);
typedef long(__stdcall *fnReadMsgs)(ULONG_I, PASSTHRU_MSG *, ULONG_I *, ULONG_I);
typedef long(__stdcall *fnWriteMsgs)(ULONG_I, PASSTHRU_MSG *, ULONG_I *, ULONG_I);
typedef long(__stdcall *fnReadVersion)(ULONG_I, char *, char *, char *);
typedef long(__stdcall *fnGetLastError)(char *);
typedef long(__stdcall *fnIoctl)(ULONG_I, ULONG_I, void *, void *);

static int failures = 0;
static void check(const char *what, long rc) {
    if (rc != 0) failures++;
    printf("  [%s] %-24s rc=%ld\n", rc == 0 ? "OK  " : "FAIL", what, rc);
}

int main(int argc, char **argv) {
    const char *dll_path = (argc > 1) ? argv[1] : "PassThru_Remote_x64.dll";
    HMODULE dll = LoadLibraryA(dll_path);
    if (!dll) {
        printf("DLL yüklenemedi: %s (hata %lu)\n", dll_path, GetLastError());
        return 2;
    }
    printf("DLL: %s\n", dll_path);

    static const char *names[] = {
        "PassThruOpen", "PassThruClose", "PassThruConnect", "PassThruDisconnect",
        "PassThruReadMsgs", "PassThruWriteMsgs", "PassThruStartMsgFilter", "PassThruStopMsgFilter",
        "PassThruStartPeriodicMsg", "PassThruStopPeriodicMsg", "PassThruSetProgrammingVoltage",
        "PassThruReadVersion", "PassThruGetLastError", "PassThruIoctl"};
    int total = (int)(sizeof(names) / sizeof(names[0]));
    int missing = 0;
    for (int i = 0; i < total; i++) {
        if (!GetProcAddress(dll, names[i])) {
            printf("  [FAIL] export yok: %s\n", names[i]);
            missing++;
        }
    }
    printf("  [%s] %d/%d export bulundu\n", missing ? "FAIL" : "OK", total - missing, total);
    if (missing) failures++;

    fnOpen Open = (fnOpen)GetProcAddress(dll, "PassThruOpen");
    fnClose Close = (fnClose)GetProcAddress(dll, "PassThruClose");
    fnConnect Connect = (fnConnect)GetProcAddress(dll, "PassThruConnect");
    fnDisconnect Disconnect = (fnDisconnect)GetProcAddress(dll, "PassThruDisconnect");
    fnReadMsgs ReadMsgs = (fnReadMsgs)GetProcAddress(dll, "PassThruReadMsgs");
    fnWriteMsgs WriteMsgs = (fnWriteMsgs)GetProcAddress(dll, "PassThruWriteMsgs");
    fnReadVersion ReadVersion = (fnReadVersion)GetProcAddress(dll, "PassThruReadVersion");
    fnGetLastError GetLastErrorFn = (fnGetLastError)GetProcAddress(dll, "PassThruGetLastError");
    fnIoctl Ioctl = (fnIoctl)GetProcAddress(dll, "PassThruIoctl");

    ULONG_I dev = 0;
    check("PassThruOpen", Open(NULL, &dev));
    printf("       device=%lu\n", (unsigned long)dev);

    char fw[80] = {0}, dllv[80] = {0}, apiv[80] = {0};
    check("PassThruReadVersion", ReadVersion(dev, fw, dllv, apiv));
    printf("       fw=%s dll=%s api=%s\n", fw, dllv, apiv);

    ULONG_I ch = 0;
    check("PassThruConnect(ISO15765)", Connect(dev, 6 /*ISO15765*/, 0, 500000, &ch));
    printf("       channel=%lu\n", (unsigned long)ch);

    PASSTHRU_MSG tx;
    memset(&tx, 0, sizeof(tx));
    tx.ProtocolID = 6;
    tx.DataSize = 4;
    tx.Data[0] = 0x02; /* ISO-TP tek kare, 2 bayt UDS */
    tx.Data[1] = 0x22;
    tx.Data[2] = 0xF1;
    tx.Data[3] = 0x90;
    ULONG_I n = 1;
    check("PassThruWriteMsgs", WriteMsgs(ch, &tx, &n, 1000));

    PASSTHRU_MSG rx;
    memset(&rx, 0, sizeof(rx));
    ULONG_I rxn = 1;
    check("PassThruReadMsgs", ReadMsgs(ch, &rx, &rxn, 1000));
    if (rxn > 0) {
        printf("       yanıt (%lu bayt):", (unsigned long)rx.DataSize);
        for (ULONG_I i = 0; i < rx.DataSize && i < 32; i++) printf(" %02X", rx.Data[i]);
        printf("\n       ASCII: ");
        for (ULONG_I i = 0; i < rx.DataSize && i < 32; i++) {
            char c = (char)rx.Data[i];
            putchar((c >= 32 && c < 127) ? c : '.');
        }
        printf("\n");
    } else {
        printf("  [FAIL] yanıt yok\n");
        failures++;
    }

    unsigned long vbatt = 0;
    check("PassThruIoctl(READ_VBATT)", Ioctl(ch, 3 /*READ_VBATT*/, NULL, &vbatt));
    printf("       VBATT=%lu mV\n", vbatt);
    if (vbatt == 0) { printf("  [FAIL] VBATT okunamadı\n"); failures++; }

    char errbuf[256] = {0};
    GetLastErrorFn(errbuf);
    printf("       son hata: '%s'\n", errbuf);

    check("PassThruDisconnect", Disconnect(ch));
    check("PassThruClose", Close(dev));

    printf("\nSONUÇ: %s (%d hata)\n", failures ? "BAŞARISIZ" : "J2534 ABI TESTİ GEÇTİ", failures);
    FreeLibrary(dll);
    return failures ? 1 : 0;
}
