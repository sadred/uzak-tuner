/**********************************************************************************************
 * abi-harness.c — Uzak Tuner `PDUAPI_Remote_x64.dll` için C ABI testi.
 *
 * ODIS'in yaptığını taklit eder: DLL'i LoadLibrary ile yükler, GetProcAddress ile 29 export'u
 * arar ve tipli çağrıları **pdu_api.h** yapılarıyla yapar. Böylece Rust içi çağrı değil,
 * gerçek C ABI (yapı yerleşimi, argüman sırası, dönüş tipleri) sınanır.
 *
 * Derleme: cl abi-harness.c /Fe:abi-harness.exe  (vcvars64 sonrası)
 * Kullanım: abi-harness.exe <PDUAPI_Remote_x64.dll yolu>
 **********************************************************************************************/

#include <windows.h>
#include <stdio.h>
#include <string.h>
#include "pdu_api.h"

typedef UNUM32 T_PDU_ERROR;

/* Export imzaları (ISO 22900-2) */
typedef T_PDU_ERROR(__stdcall *fnConstruct)(CHAR8 *, void *);
typedef T_PDU_ERROR(__stdcall *fnDestruct)(void);
typedef T_PDU_ERROR(__stdcall *fnGetVersion)(UNUM32, PDU_VERSION_DATA *);
typedef T_PDU_ERROR(__stdcall *fnModuleConnect)(UNUM32);
typedef T_PDU_ERROR(__stdcall *fnGetModuleIds)(PDU_MODULE_ITEM **);
typedef T_PDU_ERROR(__stdcall *fnGetResourceIds)(UNUM32, PDU_RSC_DATA *, PDU_RSC_ID_ITEM **);
typedef T_PDU_ERROR(__stdcall *fnGetLastError)(UNUM32, UNUM32, T_PDU_ERROR *, CHAR8 *, UNUM32 *);
typedef T_PDU_ERROR(__stdcall *fnCreateCll)(UNUM32, PDU_RSC_DATA *, UNUM32, void *, UNUM32 *, PDU_FLAG_DATA *);
typedef T_PDU_ERROR(__stdcall *fnTwoHandles)(UNUM32, UNUM32);
typedef T_PDU_ERROR(__stdcall *fnStartCop)(UNUM32, UNUM32, UNUM32, UNUM8 *, UNUM32, UNUM32 *,
                                           PDU_COP_CTRL_DATA *, void *);
typedef T_PDU_ERROR(__stdcall *fnGetEventItem)(UNUM32, UNUM32 *, PDU_EVENT_ITEM *);
typedef T_PDU_ERROR(__stdcall *fnIoCtl)(UNUM32, UNUM32, UNUM32, void *, void *);

static int failures = 0;

static void check(const char *what, T_PDU_ERROR rc, T_PDU_ERROR expected) {
    const char *mark = (rc == expected) ? "OK  " : "FAIL";
    if (rc != expected) failures++;
    printf("  [%s] %-22s rc=0x%04X (beklenen 0x%04X)\n", mark, what, rc, expected);
    fflush(stdout);   /* çökme sonrası son adımı görebilmek için */
}

int main(int argc, char **argv) {
    setvbuf(stdout, NULL, _IONBF, 0);
    const char *dll_path = (argc > 1) ? argv[1] : "PDUAPI_Remote_x64.dll";
    HMODULE dll = LoadLibraryA(dll_path);
    if (!dll) {
        printf("DLL yüklenemedi: %s (hata %lu)\n", dll_path, GetLastError());
        return 2;
    }
    printf("DLL: %s\n", dll_path);

    /* 29 export adının tamamı aranır */
    static const char *names[] = {
        "PDUConstruct", "PDUDestruct", "PDUGetVersion", "PDUModuleConnect", "PDUModuleDisconnect",
        "PDUGetModuleIds", "PDUGetResourceIds", "PDUGetResourceStatus", "PDULockResource",
        "PDUUnlockResource", "PDUGetConflictingResources", "PDUCreateComLogicalLink",
        "PDUDestroyComLogicalLink", "PDUConnect", "PDUDisconnect", "PDUGetStatus",
        "PDUStartComPrimitive", "PDUCancelComPrimitive", "PDUGetEventItem",
        "PDURegisterEventCallback", "PDUGetObjectId", "PDUGetComParam", "PDUSetComParam",
        "PDUGetUniqueRespIdTable", "PDUSetUniqueRespIdTable", "PDUIoCtl", "PDUGetLastError",
        "PDUGetTimestamp", "PDUDestroyItem"};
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

    fnConstruct Construct = (fnConstruct)GetProcAddress(dll, "PDUConstruct");
    fnDestruct Destruct = (fnDestruct)GetProcAddress(dll, "PDUDestruct");
    fnGetVersion GetVersion = (fnGetVersion)GetProcAddress(dll, "PDUGetVersion");
    fnModuleConnect ModuleConnect = (fnModuleConnect)GetProcAddress(dll, "PDUModuleConnect");
    fnGetModuleIds GetModuleIds = (fnGetModuleIds)GetProcAddress(dll, "PDUGetModuleIds");
    fnGetResourceIds GetResourceIds = (fnGetResourceIds)GetProcAddress(dll, "PDUGetResourceIds");
    fnGetLastError GetLastError = (fnGetLastError)GetProcAddress(dll, "PDUGetLastError");

    check("PDUConstruct", Construct(NULL, NULL), 0);

    /* Gerçek D-PDU API sırası: önce modül listesi, sonra bağlantı, sonra sürüm.
       (PDUGetVersion bağlı olmayan modülde PDU_ERR_MODULE_NOT_CONNECTED döner.) */
    check("PDUModuleConnect", ModuleConnect(1), 0);

    PDU_VERSION_DATA ver;
    memset(&ver, 0, sizeof(ver));
    check("PDUGetVersion", GetVersion(1, &ver), 0);
    printf("       hw=%s fw=%s vendor=%s api=%s\n", ver.HwName, ver.FwName, ver.VendorName,
           ver.PDUApiSwName);
    printf("       fw_version=0x%08X mvci1=0x%08X mvci2=0x%08X\n", (unsigned)ver.FwVersion,
           (unsigned)ver.MVCI_Part1StandardVersion, (unsigned)ver.MVCI_Part2StandardVersion);

    PDU_MODULE_DATA modules[4];
    memset(modules, 0, sizeof(modules));
    PDU_MODULE_ITEM item;
    memset(&item, 0, sizeof(item));
    item.pModuleData = modules;
    PDU_MODULE_ITEM *itemPtr = NULL;
    check("PDUGetModuleIds", GetModuleIds(&itemPtr), 0);
    if (itemPtr) item = *itemPtr;
    printf("       item_type=0x%04X entries=%u module_type=0x%02X name='%s'\n",
           (unsigned)item.ItemType, (unsigned)item.NumEntries,
           item.pModuleData ? (unsigned)item.pModuleData->ModuleTypeId : 0,
           (item.pModuleData && item.pModuleData->pVendorModuleName)
               ? item.pModuleData->pVendorModuleName
               : "");

    /* Kaynak filtresi: gerçek D-PDU API'si bus tipi/protokol olmadan kaynak listesi vermez. */
    PDU_RSC_DATA rscFilter;
    memset(&rscFilter, 0, sizeof(rscFilter));
    {
        typedef T_PDU_ERROR(__stdcall * fnGetObjectId2)(UNUM32, CHAR8 *, UNUM32 *);
        fnGetObjectId2 G = (fnGetObjectId2)GetProcAddress(dll, "PDUGetObjectId");
        UNUM32 bus = 0, proto = 0;
        if (G) {
            T_PDU_ERROR r1 = G(0x8022, "ISO_11898_2_DWCAN", &bus);
            T_PDU_ERROR r2 = G(0x8021, "ISO_15765_3_on_ISO_15765_2", &proto);
            printf("       [dbg] bus=0x%X (rc=0x%X) proto=0x%X (rc=0x%X)\n",
                   (unsigned)bus, (unsigned)r1, (unsigned)proto, (unsigned)r2);
            fflush(stdout);
        }
        rscFilter.BusTypeId = bus;
        rscFilter.ProtocolId = proto;
        /* CAN_H (pin 6, PINTYPE HI=4097) + CAN_L (pin 14, PINTYPE LOW=4098) */
        static PDU_PIN_DATA canPins[2];
        canPins[0].DLCPinNumber = 6;
        canPins[0].DLCPinTypeId = 4097;
        canPins[1].DLCPinNumber = 14;
        canPins[1].DLCPinTypeId = 4098;
        rscFilter.NumPinData = 2;
        rscFilter.pDLCPinData = canPins;
    }

    UNUM32 ids[8];
    UNUM32 firstId = 0;
    PDU_RSC_ID_ITEM_DATA entry;
    memset(&entry, 0, sizeof(entry));
    PDU_RSC_ID_ITEM rsc;
    memset(&rsc, 0, sizeof(rsc));
    rsc.pResourceIdDataArray = &entry;
    PDU_RSC_ID_ITEM *rscPtr = NULL;
    check("PDUGetResourceIds", GetResourceIds(1, &rscFilter, &rscPtr), 0);
    if (rscPtr) rsc = *rscPtr;
    printf("       [dbg] rscPtr=%p ItemType=0x%X NumModules=%u pData=%p\n",
           (void *)rscPtr, (unsigned)rsc.ItemType, (unsigned)rsc.NumModules,
           (void *)rsc.pResourceIdDataArray);
    fflush(stdout);
    if (rsc.pResourceIdDataArray && rsc.pResourceIdDataArray->pResourceIdArray) {
        UNUM32 n = rsc.pResourceIdDataArray->NumIds;
        if (n > 8) n = 8;
        printf("       ids:");
        for (UNUM32 i = 0; i < n; i++) {
            ids[i] = rsc.pResourceIdDataArray->pResourceIdArray[i];
            if (i == 0) firstId = ids[i];
            printf(" %lu", (unsigned long)ids[i]);
        }
        printf("\n");
    }

    T_PDU_ERROR err = 0xFFFF;
    CHAR8 text[256];
    UNUM32 size = sizeof(text);
    GetLastError(1, 0, &err, text, &size);
    printf("       son hata=0x%04X '%s'\n", err, text);


    /* ---------------- UDS yolu (ComLogicalLink -> ComPrimitive) ---------------- */
    fnCreateCll CreateCll = (fnCreateCll)GetProcAddress(dll, "PDUCreateComLogicalLink");
    fnTwoHandles Connect = (fnTwoHandles)GetProcAddress(dll, "PDUConnect");
    fnTwoHandles Disconnect = (fnTwoHandles)GetProcAddress(dll, "PDUDisconnect");
    fnTwoHandles DestroyCll = (fnTwoHandles)GetProcAddress(dll, "PDUDestroyComLogicalLink");
    fnStartCop StartCop = (fnStartCop)GetProcAddress(dll, "PDUStartComPrimitive");
    fnGetEventItem GetEventItem = (fnGetEventItem)GetProcAddress(dll, "PDUGetEventItem");
    fnIoCtl IoCtl = (fnIoCtl)GetProcAddress(dll, "PDUIoCtl");

    PDU_RSC_DATA rscData = rscFilter;
    PDU_FLAG_DATA cllFlags;
    memset(&cllFlags, 0, sizeof(cllFlags));
    UNUM32 cll = 0;
    UNUM32 useId = (firstId != 0) ? firstId : 77;
    printf("       kaynak id=%lu\n", (unsigned long)useId);
    fflush(stdout);
    check("PDUCreateComLogicalLink", CreateCll(1, &rscData, useId, NULL, &cll, &cllFlags), 0);
    printf("       cll=%lu\n", (unsigned long)cll);

    check("PDUConnect", Connect(1, cll), 0);

    /* ---------------- ComParam turu: Get -> Set -> Get ---------------- */
    {
        typedef struct {
            UNUM32 ItemType;
            UNUM32 ComParamId;
            UNUM32 ComParamDataType;
            UNUM32 ComParamClass;
            void *pComParamData;
        } CP_ITEM;
        typedef T_PDU_ERROR(__stdcall * fnGetComParam)(UNUM32, UNUM32, const char *, CP_ITEM *);
        typedef T_PDU_ERROR(__stdcall * fnSetComParam)(UNUM32, UNUM32, CP_ITEM *);
        fnGetComParam GetComParam = (fnGetComParam)GetProcAddress(dll, "PDUGetComParam");
        fnSetComParam SetComParam = (fnSetComParam)GetProcAddress(dll, "PDUSetComParam");

        UNUM32 cpval = 0;
        CP_ITEM cp;
        memset(&cp, 0, sizeof(cp));
        cp.ItemType = 0x1200;
        cp.pComParamData = &cpval;
        T_PDU_ERROR rc = GetComParam(1, cll, "CP_CanPhysReqId", &cp);
        check("PDUGetComParam", rc, 0);
        printf("       id=0x%X dt=0x%X class=%lu value=0x%X\n", cp.ComParamId,
               (unsigned)cp.ComParamDataType, (unsigned long)cp.ComParamClass, cpval);
        if (cpval != 0x7E0) { printf("  [FAIL] beklenen 0x7E0\n"); failures++; }

        UNUM32 newval = 0x7E8;
        CP_ITEM cw;
        memset(&cw, 0, sizeof(cw));
        cw.ItemType = 0x1200;
        cw.ComParamId = cp.ComParamId;
        cw.ComParamDataType = cp.ComParamDataType;
        cw.ComParamClass = cp.ComParamClass;
        cw.pComParamData = &newval;
        check("PDUSetComParam", SetComParam(1, cll, &cw), 0);

        UNUM32 back = 0;
        CP_ITEM cp2;
        memset(&cp2, 0, sizeof(cp2));
        cp2.ItemType = 0x1200;
        cp2.pComParamData = &back;
        check("PDUGetComParam(geri okuma)", GetComParam(1, cll, "CP_CanPhysReqId", &cp2), 0);
        printf("       geri okunan=0x%X (beklenen 0x7E8)\n", back);
        if (back != 0x7E8) { printf("  [FAIL] ComParam yazma uçtan uca çalışmadı\n"); failures++; }
    }


    UNUM8 request[3] = {0x22, 0xF1, 0x90};
    UNUM32 cop = 0;
    PDU_COP_CTRL_DATA ctrl;
    memset(&ctrl, 0, sizeof(ctrl));
    ctrl.Time = 5000;
    ctrl.NumSendCycles = 1;
    ctrl.NumReceiveCycles = 1;
    check("PDUStartComPrimitive", StartCop(1, cll, PDU_COPT_SENDRECV, request, 3, &cop, &ctrl, NULL), 0);
    printf("       cop=%lu\n", (unsigned long)cop);

    PDU_EVENT_ITEM evt;
    memset(&evt, 0, sizeof(evt));
    UNUM32 evtCll = 0;
    check("PDUGetEventItem", GetEventItem(1, &evtCll, &evt), 0);
    if (evt.pData) {
        PDU_RESULT_DATA *res = (PDU_RESULT_DATA *)evt.pData;
        printf("       item_type=0x%04X hCop=%lu veri=%lu bayt:", (unsigned)evt.ItemType,
               (unsigned long)evt.hCop, (unsigned long)res->NumDataBytes);
        for (UNUM32 i = 0; i < res->NumDataBytes && i < 32; i++) {
            printf(" %02X", res->pDataBytes[i]);
        }
        printf("\n       ASCII: ");
        for (UNUM32 i = 0; i < res->NumDataBytes && i < 32; i++) {
            char c = (char)res->pDataBytes[i];
            putchar((c >= 32 && c < 127) ? c : '.');
        }
        printf("\n");
    }

    /* VBATT IOCTL (Softing: 5) */
    UNUM8 battOut[8];
    memset(battOut, 0, sizeof(battOut));
    PDU_PARAM_BYTEFIELD_DATA bf;
    memset(&bf, 0, sizeof(bf));
    bf.ParamMaxLen = sizeof(battOut);
    bf.pDataArray = battOut;
    if (IoCtl(1, cll, 5, NULL, &bf) == 0 && bf.ParamActLen >= 4) {
        unsigned mv = (unsigned)battOut[0] | ((unsigned)battOut[1] << 8) | ((unsigned)battOut[2] << 16) |
                      ((unsigned)battOut[3] << 24);
        printf("  [OK  ] PDUIoCtl(5 VBATT)      %u mV\n", mv);
    } else {
        printf("  [FAIL] PDUIoCtl(5 VBATT)      veri yok\n");
        failures++;
    }

    check("PDUDisconnect", Disconnect(1, cll), 0);
    check("PDUDestroyComLogicalLink", DestroyCll(1, cll), 0);

    check("PDUDestruct", Destruct(), 0);

    printf("\nSONUÇ: %s (%d hata)\n", failures ? "BAŞARISIZ" : "C ABI TESTİ GEÇTİ", failures);
    FreeLibrary(dll);
    return failures ? 1 : 0;
}
