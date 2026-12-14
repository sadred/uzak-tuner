//! Vendor D-PDU DLL'ini süreç içinde yükleyip ISO 22900-2 çağrılarını iletir.
//!
//! Kısıt: DLL bitliği süreç bitliğiyle aynı olmalı. x86 vendor DLL'i 64-bit ajan sürecine
//! yüklenemez → ayrı helper süreç gerekir (sonraki faz). Burada yükleme reddedilir ve
//! `PDU_ERR_VALUE_NOT_SUPPORTED` döner.

use std::ffi::{c_char, c_void, CStr, CString};
use std::path::{Path, PathBuf};
use ut_dpdu_abi::{
    pt, PduCopCtrlData, PduEcuUniqueRespData, PduEventItem, PduFlagData, PduModuleData,
    PduModuleItem, PduParamBytefieldData, PduParamItem, PduResultData, PduRscConflictData,
    PduRscConflictItem, PduRscData, PduRscIdItem, PduRscIdItemData, PduRscStatusData,
    PduRscStatusItem, PduUniqueRespIdTableItem, PduVersionData, PDU_ERR_VALUE_NOT_SUPPORTED,
    PDU_IT_MODULE_ID, PDU_IT_PARAM, PDU_IT_RESULT, PDU_IT_RSC_CONFLICT, PDU_IT_RSC_ID,
    PDU_IT_RSC_STATUS, PDU_IT_UNIQUE_RESP_ID_TABLE,
};
use ut_dpdu_api::{ComParamWrite, ParamValue, UniqueRespEntry};
use ut_dpdu_api::{ModuleData, VersionData};

pub struct VendorApi {
    lib: libloading::Library,
    pub path: PathBuf,
}

// Vendor çağrıları tek iş parçacığından, mutex altında yapılır.
unsafe impl Send for VendorApi {}

type FnConstruct = unsafe extern "system" fn(*const c_char, *mut c_void) -> u32;
type FnDestruct = unsafe extern "system" fn() -> u32;
type FnGetVersion = unsafe extern "system" fn(u32, *mut PduVersionData) -> u32;
type FnModuleConnect = unsafe extern "system" fn(u32) -> u32;
// ISO 22900-2 (Softing SDK başlığı): liste çağrıları **işaretçinin işaretçisini** alır.
type FnGetModuleIds = unsafe extern "system" fn(*mut *mut PduModuleItem) -> u32;
type FnGetResourceIds =
    unsafe extern "system" fn(u32, *mut PduRscData, *mut *mut PduRscIdItem) -> u32;
type FnGetResourceStatus = unsafe extern "system" fn(*mut PduRscStatusItem) -> u32;
type FnGetLastError = unsafe extern "system" fn(
    u32,          // hMod
    u32,          // hCLL
    *mut u32,     // T_PDU_ERR_EVT *pErrorCode
    *mut u32,     // UNUM32 *phCoP
    *mut u32,     // UNUM32 *pTimestamp
    *mut u32,     // UNUM32 *pExtraErrorInfo
) -> u32;
type FnCreateCll =
    unsafe extern "system" fn(u32, *mut PduRscData, u32, *mut c_void, *mut u32, *mut PduFlagData) -> u32;
type FnTwoHandles = unsafe extern "system" fn(u32, u32) -> u32;
type FnStartCop = unsafe extern "system" fn(
    u32,
    u32,
    u32,
    *const u8,
    u32,
    *mut u32,
    *mut PduCopCtrlData,
    *mut c_void,
) -> u32;
type FnGetEvent = unsafe extern "system" fn(u32, *mut u32, *mut PduEventItem) -> u32;
type FnIoCtl = unsafe extern "system" fn(u32, u32, u32, *mut c_void, *mut c_void) -> u32;
type FnOneHandle = unsafe extern "system" fn(u32) -> u32;
type FnGetComParam =
    unsafe extern "system" fn(u32, u32, *const c_char, *mut PduParamItem) -> u32;
type FnSetComParam = unsafe extern "system" fn(u32, u32, *mut PduParamItem) -> u32;
type FnUniqueTable =
    unsafe extern "system" fn(u32, u32, *mut PduUniqueRespIdTableItem) -> u32;
type FnGetObjectId = unsafe extern "system" fn(u32, *const c_char, *mut u32) -> u32;
type FnConflicts = unsafe extern "system" fn(u32, u32, *mut PduRscConflictItem) -> u32;

impl VendorApi {
    pub fn load(path: impl AsRef<Path>) -> anyhow::Result<Self> {
        let path = path.as_ref().to_path_buf();
        let lib = unsafe { libloading::Library::new(&path) }
            .map_err(|e| anyhow::anyhow!("vendor DLL yüklenemedi ({}): {e}", path.display()))?;
        Ok(Self { lib, path })
    }

    fn sym<T>(&self, name: &[u8]) -> Option<T>
    where
        T: Copy,
    {
        unsafe { self.lib.get::<T>(name).ok().map(|s| *s) }
    }

    pub fn construct(&self, setup: &str) -> u32 {
        let Some(f) = self.sym::<FnConstruct>(b"PDUConstruct\0") else {
            return PDU_ERR_VALUE_NOT_SUPPORTED;
        };
        let c = CString::new(setup).unwrap_or_default();
        unsafe { f(c.as_ptr(), std::ptr::null_mut()) }
    }


    pub fn destruct(&self, _h_mod: u32) -> u32 {
        match self.sym::<FnDestruct>(b"PDUDestruct\0") {
            Some(f) => unsafe { f() },
            None => PDU_ERR_VALUE_NOT_SUPPORTED,
        }
    }


    pub fn get_version(&self) -> Result<VersionData, u32> {
        let Some(f) = self.sym::<FnGetVersion>(b"PDUGetVersion\0") else {
            return Err(PDU_ERR_VALUE_NOT_SUPPORTED);
        };
        let mut raw = PduVersionData::default();
        let rc = unsafe { f(1, &mut raw) };
        if rc != 0 {
            return Err(rc);
        }
        Ok(VersionData {
            hardware_version: unsafe { cstr(&raw.hw_name) },
            firmware_version: unsafe { cstr(&raw.fw_name) },
            serial_number: format!("0x{:08X}", raw.hw_serial_number),
            hardware_serial: format!("0x{:08X}", raw.hw_serial_number),
            standard_version: format!(
                "ISO 22900-2 (MVCI {}.{})",
                raw.mvci_part1_standard_version, raw.mvci_part2_standard_version
            ),
            mvci_part1: fmt_ver(raw.mvci_part1_standard_version),
            mvci_part2: fmt_ver(raw.mvci_part2_standard_version),
        })
    }

    pub fn module_connect(&self, h_mod: u32) -> u32 {
        match self.sym::<FnModuleConnect>(b"PDUModuleConnect\0") {
            Some(f) => unsafe { f(h_mod) },
            None => PDU_ERR_VALUE_NOT_SUPPORTED,
        }
    }

    pub fn module_disconnect(&self, h_mod: u32) -> u32 {
        match self.sym::<FnModuleConnect>(b"PDUModuleDisconnect\0") {
            Some(f) => unsafe { f(h_mod) },
            None => PDU_ERR_VALUE_NOT_SUPPORTED,
        }
    }


    pub fn get_module_ids(&self, _h_mod: u32) -> Result<Vec<ModuleData>, u32> {
        let Some(f) = self.sym::<FnGetModuleIds>(b"PDUGetModuleIds\0") else {
            return Err(PDU_ERR_VALUE_NOT_SUPPORTED);
        };
        // ISO: PDUGetModuleIds(PDU_MODULE_ITEM **pModuleIdList) — API kendi listesini döndürür.
        let mut list: *mut PduModuleItem = std::ptr::null_mut();
        let rc = unsafe { f(&mut list) };
        if rc != 0 {
            return Err(rc);
        }
        if list.is_null() {
            return Ok(Vec::new());
        }
        let item = unsafe { &*list };
        let base = item.p_module_data;
        if base.is_null() {
            return Ok(Vec::new());
        }
        let count = item.num_entries as usize;
        let mut out = Vec::with_capacity(count);
        for i in 0..count {
            let md = unsafe { &*base.add(i) };
            out.push(ModuleData {
                module_type_id: md.module_type_id,
                module_name: unsafe { cstr_opt(md.p_vendor_module_name) },
                vendor_name: unsafe { cstr_opt(md.p_vendor_additional_info) },
                version: String::new(),
                serial_number: None,
                vci_serial: Some(format!("{}", md.h_mod)),
                h_mod: md.h_mod,
            });
        }
        Ok(out)
    }


    pub fn get_resource_ids(&self, h_mod: u32, module_id: u32) -> Result<Vec<u32>, u32> {
        self.get_resource_ids_full(h_mod, module_id, 0, 0, &[])
    }

    /// ISO: PDUGetResourceIds(hMod, PDU_RSC_DATA*, PDU_RSC_ID_ITEM**)
    pub fn get_resource_ids_full(
        &self,
        h_mod: u32,
        _module_id: u32,
        bus_type_id: u32,
        protocol_id: u32,
        pins: &[(u32, u32)],
    ) -> Result<Vec<u32>, u32> {
        let Some(f) = self.sym::<FnGetResourceIds>(b"PDUGetResourceIds\0") else {
            return Err(PDU_ERR_VALUE_NOT_SUPPORTED);
        };
        let mut pin_data: Vec<ut_dpdu_abi::PduPinData> = pins
            .iter()
            .map(|(p, t)| ut_dpdu_abi::PduPinData { dlc_pin_number: *p, dlc_pin_type_id: *t })
            .collect();
        let mut rsc = PduRscData {
            bus_type_id,
            protocol_id,
            num_pin_data: pin_data.len() as u32,
            p_dlc_pin_data: if pin_data.is_empty() {
                std::ptr::null_mut()
            } else {
                pin_data.as_mut_ptr()
            },
        };
        let mut list: *mut PduRscIdItem = std::ptr::null_mut();
        let rc = unsafe { f(h_mod, &mut rsc, &mut list) };
        if rc != 0 {
            return Err(rc);
        }
        if list.is_null() {
            return Ok(Vec::new());
        }
        let item = unsafe { &*list };
        let mut ids = Vec::new();
        if !item.p_resource_id_data_array.is_null() {
            for m in 0..item.num_modules as usize {
                let d = unsafe { &*item.p_resource_id_data_array.add(m) };
                if d.p_resource_id_array.is_null() {
                    continue;
                }
                for i in 0..d.num_ids as usize {
                    ids.push(unsafe { *d.p_resource_id_array.add(i) });
                }
            }
        }
        Ok(ids)
    }


    pub fn get_resource_status(&self, h_mod: u32, resource_id: u32) -> Result<(u32, u32), u32> {
        let Some(f) = self.sym::<FnGetResourceStatus>(b"PDUGetResourceStatus\0") else {
            return Err(PDU_ERR_VALUE_NOT_SUPPORTED);
        };
        // ISO: PDUGetResourceStatus(PDU_RSC_STATUS_ITEM *pItem) — sorgu item içinde.
        let mut st_buf: Vec<PduRscStatusData> = vec![PduRscStatusData { h_mod, resource_id, resource_status: 0 }];
        let mut item = PduRscStatusItem {
            item_type: PDU_IT_RSC_STATUS,
            num_entries: 1,
            p_resource_status_data: st_buf.as_mut_ptr(),
        };
        let rc = unsafe { f(&mut item) };
        if rc != 0 {
            return Err(rc);
        }
        let out = unsafe { *st_buf.as_ptr() };
        Ok((out.h_mod, out.resource_status))
    }


    // ---- ComLogicalLink / ComPrimitive yolu (UDS) -------------------------

    pub fn create_cll(
        &self,
        h_mod: u32,
        resource_id: u32,
        bus_type_id: u32,
        protocol_id: u32,
        pins: &[(u32, u32)],
    ) -> Result<u32, u32> {
        let Some(f) = self.sym::<FnCreateCll>(b"PDUCreateComLogicalLink\0") else {
            return Err(PDU_ERR_VALUE_NOT_SUPPORTED);
        };
        let mut pin_data: Vec<ut_dpdu_abi::PduPinData> = pins
            .iter()
            .map(|(p, t)| ut_dpdu_abi::PduPinData { dlc_pin_number: *p, dlc_pin_type_id: *t })
            .collect();
        // ISO PDU_RSC_DATA: çağıranın verdiği bus tipi / protokol / pinler aynen geçirilir.
        let mut rsc = PduRscData {
            bus_type_id,
            protocol_id,
            num_pin_data: pin_data.len() as u32,
            p_dlc_pin_data: if pin_data.is_empty() {
                std::ptr::null_mut()
            } else {
                pin_data.as_mut_ptr()
            },
        };
        let mut cll = 0u32;
        let mut flags = PduFlagData::default();
        let rc = unsafe {
            f(
                h_mod,
                &mut rsc,
                resource_id,
                std::ptr::null_mut(),
                &mut cll,
                &mut flags,
            )
        };
        if rc == 0 {
            Ok(cll)
        } else {
            Err(rc)
        }
    }

    /// ISO: PDUGetObjectId(T_PDU_OBJT, CHAR8* shortName, UNUM32* pId)
    pub fn get_object_id(&self, obj_type: u32, name: &str) -> Result<u32, u32> {
        let Some(f) = self.sym::<FnGetObjectId>(b"PDUGetObjectId\0") else {
            return Err(PDU_ERR_VALUE_NOT_SUPPORTED);
        };
        let c = CString::new(name).unwrap_or_default();
        let mut id = 0u32;
        let rc = unsafe { f(obj_type, c.as_ptr(), &mut id) };
        if rc == 0 { Ok(id) } else { Err(rc) }
    }

    pub fn destroy_cll(&self, h_cll: u32) -> u32 {
        match self.sym::<FnTwoHandles>(b"PDUDestroyComLogicalLink\0") {
            Some(f) => unsafe { f(1, h_cll) },
            None => PDU_ERR_VALUE_NOT_SUPPORTED,
        }
    }

    pub fn connect(&self, h_cll: u32) -> u32 {
        match self.sym::<FnTwoHandles>(b"PDUConnect\0") {
            Some(f) => unsafe { f(1, h_cll) },
            None => PDU_ERR_VALUE_NOT_SUPPORTED,
        }
    }

    pub fn disconnect(&self, h_cll: u32) -> u32 {
        match self.sym::<FnTwoHandles>(b"PDUDisconnect\0") {
            Some(f) => unsafe { f(1, h_cll) },
            None => PDU_ERR_VALUE_NOT_SUPPORTED,
        }
    }

    /// UDS isteği gönderir; dönen tanıtıcı `get_event` ile yanıtı verir.
    pub fn start_cop(&self, h_cll: u32, cp_type: u32, data: &[u8]) -> Result<u32, u32> {
        let Some(f) = self.sym::<FnStartCop>(b"PDUStartComPrimitive\0") else {
            return Err(PDU_ERR_VALUE_NOT_SUPPORTED);
        };
        let mut cop = PduCopCtrlData::default();
        cop.time = 5000;
        cop.num_send_cycles = 1;
        cop.num_receive_cycles = 1;
        let mut h_cop = 0u32;
        let rc = unsafe {
            f(
                1,
                h_cll,
                cp_type,
                data.as_ptr(),
                data.len() as u32,
                &mut h_cop,
                &mut cop,
                std::ptr::null_mut(),
            )
        };
        if rc == 0 {
            Ok(h_cop)
        } else {
            Err(rc)
        }
    }

    pub fn cancel_cop(&self, h_cop: u32) -> u32 {
        match self.sym::<FnTwoHandles>(b"PDUCancelComPrimitive\0") {
            Some(f) => unsafe { f(1, h_cop) },
            None => PDU_ERR_VALUE_NOT_SUPPORTED,
        }
    }

    /// Vendor olay kuyruğundan bir olay çeker (boşsa `Ok(None)`).
    pub fn get_event(&self) -> Result<Option<VendorEvent>, u32> {
        let Some(f) = self.sym::<FnGetEvent>(b"PDUGetEventItem\0") else {
            return Err(PDU_ERR_VALUE_NOT_SUPPORTED);
        };
        let mut item = PduEventItem::default();
        let mut cll = 0u32;
        let rc = unsafe { f(1, &mut cll, &mut item) };
        if rc != 0 {
            // 0x71 = kuyruk boş
            return Ok(None);
        }
        let mut data = Vec::new();
        if item.item_type == PDU_IT_RESULT && !item.p_data.is_null() {
            let res = unsafe { &*(item.p_data as *const PduResultData) };
            if !res.p_data_bytes.is_null() && res.num_data_bytes > 0 {
                data = unsafe {
                    std::slice::from_raw_parts(res.p_data_bytes, res.num_data_bytes as usize)
                        .to_vec()
                };
            }
        }
        Ok(Some(VendorEvent { h_cop: item.h_cop, item_type: item.item_type, data, timestamp: item.timestamp }))
    }

    /// IOCTL: çıktı baytlarını döner (ör. VBATT için 4 bayt LE).
    pub fn ioctl(&self, h_cll: u32, ioctl_id: u32, input: &[u8]) -> Result<Vec<u8>, u32> {
        let Some(f) = self.sym::<FnIoCtl>(b"PDUIoCtl\0") else {
            return Err(PDU_ERR_VALUE_NOT_SUPPORTED);
        };
        // Giriş byte dizisi PDU_IO_BYTEARRAY_DATA olarak verilir; çıkış için 64 baytlık tampon.
        let mut in_buf = input.to_vec();
        let mut in_struct = ut_dpdu_abi::PduParamBytefieldData {
            param_max_len: in_buf.len() as u32,
            param_act_len: in_buf.len() as u32,
            p_data_array: if in_buf.is_empty() { std::ptr::null_mut() } else { in_buf.as_mut_ptr() },
        };
        let mut out = vec![0u8; 64];
        let mut out_struct = ut_dpdu_abi::PduParamBytefieldData {
            param_max_len: out.len() as u32,
            param_act_len: 0,
            p_data_array: out.as_mut_ptr(),
        };
        let rin = if input.is_empty() {
            std::ptr::null_mut()
        } else {
            &mut in_struct as *mut _ as *mut c_void
        };
        let rc = unsafe { f(1, h_cll, ioctl_id, rin, &mut out_struct as *mut _ as *mut c_void) };
        if rc != 0 {
            return Err(rc);
        }
        out.truncate(out_struct.param_act_len.min(out.len() as u32) as usize);
        Ok(out)
    }


    // ---- ComParam --------------------------------------------------------

    /// `PDUGetComParam`: ad → (id, tip, sınıf, değer).
    ///
    /// Vendor, `pComParamData` işaretçisini ComParam veri tipine göre yorumlar. Tip önceden
    /// bilinmediği için 256 baytlık bir alan hem bytefield yapısı hem skaler olarak sunulur;
    /// dönen `ComParamDataType`'a göre okunur.
    pub fn get_com_param(
        &self,
        h_cll: u32,
        name: &str,
    ) -> Result<(u32, u32, u32, ParamValue), u32> {
        let Some(f) = self.sym::<FnGetComParam>(b"PDUGetComParam\0") else {
            return Err(PDU_ERR_VALUE_NOT_SUPPORTED);
        };
        let cname = CString::new(name).map_err(|_| PDU_ERR_VALUE_NOT_SUPPORTED)?;
        let mut arena = vec![0u8; 256];
        let mut bf = PduParamBytefieldData {
            param_max_len: arena.len() as u32,
            param_act_len: 0,
            p_data_array: arena.as_mut_ptr(),
        };
        let mut item = PduParamItem {
            item_type: PDU_IT_PARAM,
            com_param_id: 0,
            com_param_data_type: 0,
            com_param_class: 0,
            p_com_param_data: &mut bf as *mut _ as *mut c_void,
        };
        let rc = unsafe { f(1, h_cll, cname.as_ptr(), &mut item) };
        if rc != 0 {
            return Err(rc);
        }
        let dt = item.com_param_data_type;
        // skaler tipler: vendor `pComParamData`'yı doğrudan skaler sanıp ilk baytlara yazar
        let scalar = unsafe { *(item.p_com_param_data as *const u32) };
        let value = match dt {
            pt::UNUM32 => ParamValue::I32 { value: scalar as i32 },
            pt::SNUM32 => ParamValue::I32 { value: scalar as i32 },
            pt::UNUM16 => ParamValue::I32 { value: (scalar & 0xFFFF) as i32 },
            pt::SNUM16 => ParamValue::I32 { value: (scalar as u16 as i16) as i32 },
            pt::UNUM8 => ParamValue::I32 { value: (scalar & 0xFF) as i32 },
            pt::SNUM8 => ParamValue::I32 { value: (scalar as u8 as i8) as i32 },
            pt::BYTEFIELD => {
                let bf = unsafe { &*(item.p_com_param_data as *const PduParamBytefieldData) };
                let n = bf.param_act_len.min(bf.param_max_len) as usize;
                let bytes = if bf.p_data_array.is_null() || n == 0 {
                    Vec::new()
                } else {
                    unsafe { std::slice::from_raw_parts(bf.p_data_array, n) }.to_vec()
                };
                ParamValue::ByteArray { bytes }
            }
            _ => ParamValue::I32 { value: scalar as i32 },
        };
        Ok((item.com_param_id, dt, item.com_param_class, value))
    }

    /// `PDUSetComParam`: sayısal kimlik + tip + değer ile yazar.
    pub fn set_com_param(&self, h_cll: u32, writes: &[ComParamWrite]) -> Result<(), u32> {
        let Some(f) = self.sym::<FnSetComParam>(b"PDUSetComParam\0") else {
            return Err(PDU_ERR_VALUE_NOT_SUPPORTED);
        };
        for w in writes {
            let mut scalars = [0u8; 8];
            let mut bytes: Vec<u8> = Vec::new();
            let mut bf = PduParamBytefieldData {
                param_max_len: 0,
                param_act_len: 0,
                p_data_array: std::ptr::null_mut(),
            };
            let ptr: *mut c_void = match &w.value {
                ParamValue::I32 { value } => {
                    scalars[..4].copy_from_slice(&(*value as i32).to_le_bytes());
                    scalars.as_mut_ptr() as *mut c_void
                }
                ParamValue::I64 { value } => {
                    scalars.copy_from_slice(&value.to_le_bytes());
                    scalars.as_mut_ptr() as *mut c_void
                }
                ParamValue::F64 { value } => {
                    scalars.copy_from_slice(&value.to_le_bytes());
                    scalars.as_mut_ptr() as *mut c_void
                }
                ParamValue::Str { value } => {
                    bytes = value.as_bytes().to_vec();
                    bf = PduParamBytefieldData {
                        param_max_len: bytes.len() as u32,
                        param_act_len: bytes.len() as u32,
                        p_data_array: bytes.as_mut_ptr(),
                    };
                    &mut bf as *mut _ as *mut c_void
                }
                ParamValue::ByteArray { bytes: b } => {
                    bytes = b.clone();
                    bf = PduParamBytefieldData {
                        param_max_len: bytes.len() as u32,
                        param_act_len: bytes.len() as u32,
                        p_data_array: bytes.as_mut_ptr(),
                    };
                    &mut bf as *mut _ as *mut c_void
                }
            };
            let mut item = PduParamItem {
                item_type: PDU_IT_PARAM,
                com_param_id: w.com_param_id,
                com_param_data_type: w.data_type,
                com_param_class: w.com_param_class,
                p_com_param_data: ptr,
            };
            let rc = unsafe { f(1, h_cll, &mut item) };
            if rc != 0 {
                return Err(rc);
            }
        }
        Ok(())
    }

    // ---- UniqueRespIdTable ----------------------------------------------

    pub fn get_unique_resp_table(&self, h_cll: u32) -> Result<Vec<UniqueRespEntry>, u32> {
        let Some(f) = self.sym::<FnUniqueTable>(b"PDUGetUniqueRespIdTable\0") else {
            return Err(PDU_ERR_VALUE_NOT_SUPPORTED);
        };
        let mut entries: Vec<PduEcuUniqueRespData> = vec![PduEcuUniqueRespData::default(); 8];
        let mut item = PduUniqueRespIdTableItem {
            item_type: PDU_IT_UNIQUE_RESP_ID_TABLE,
            num_entries: entries.len() as u32,
            p_unique_data: entries.as_mut_ptr(),
        };
        let rc = unsafe { f(1, h_cll, &mut item) };
        if rc != 0 {
            return Err(rc);
        }
        let n = (item.num_entries as usize).min(entries.len());
        let base = if item.p_unique_data.is_null() {
            entries.as_ptr()
        } else {
            item.p_unique_data
        };
        let mut out = Vec::new();
        for i in 0..n {
            let e = unsafe { &*base.add(i) };
            let mut params = Vec::new();
            if !e.p_params.is_null() {
                for j in 0..(e.num_param_items as usize).min(32) {
                    let it = unsafe { &*e.p_params.add(j) };
                    params.push(read_param_write(it));
                }
            }
            out.push(UniqueRespEntry { unique_resp_id: e.unique_resp_identifier, params });
        }
        Ok(out)
    }

    pub fn set_unique_resp_table(&self, h_cll: u32, entries: &[UniqueRespEntry]) -> Result<(), u32> {
        let Some(f) = self.sym::<FnUniqueTable>(b"PDUSetUniqueRespIdTable\0") else {
            return Err(PDU_ERR_VALUE_NOT_SUPPORTED);
        };
        // Sahne arkası bellek: her satır için parametre dizisi ve değer tamponları.
        let mut row_data: Vec<PduEcuUniqueRespData> = Vec::new();
        let mut param_store: Vec<Vec<PduParamItem>> = Vec::new();
        let mut value_store: Vec<Vec<u8>> = Vec::new();
        for e in entries {
            let mut items = Vec::new();
            for p in &e.params {
                let mut buf: Vec<u8> = match &p.value {
                    ParamValue::ByteArray { bytes } => bytes.clone(),
                    ParamValue::Str { value } => value.as_bytes().to_vec(),
                    ParamValue::I32 { value } => (*value as i32).to_le_bytes().to_vec(),
                    ParamValue::I64 { value } => value.to_le_bytes().to_vec(),
                    ParamValue::F64 { value } => value.to_le_bytes().to_vec(),
                };
                let ptr = if matches!(p.value, ParamValue::ByteArray { .. } | ParamValue::Str { .. }) {
                    // bytefield yapısı için ayrı tampon
                    let mut bf = PduParamBytefieldData {
                        param_max_len: buf.len() as u32,
                        param_act_len: buf.len() as u32,
                        p_data_array: buf.as_mut_ptr(),
                    };
                    value_store.push(buf);
                    let raw = std::mem::replace(&mut bf, PduParamBytefieldData {
                        param_max_len: 0,
                        param_act_len: 0,
                        p_data_array: std::ptr::null_mut(),
                    });
                    let boxed = Box::into_raw(Box::new(raw));
                    boxed as *mut c_void
                } else {
                    value_store.push(buf);
                    value_store.last_mut().unwrap().as_mut_ptr() as *mut c_void
                };
                items.push(PduParamItem {
                    item_type: PDU_IT_PARAM,
                    com_param_id: p.com_param_id,
                    com_param_data_type: p.data_type,
                    com_param_class: p.com_param_class,
                    p_com_param_data: ptr,
                });
            }
            param_store.push(items);
            row_data.push(PduEcuUniqueRespData {
                unique_resp_identifier: e.unique_resp_id,
                num_param_items: 0,
                p_params: std::ptr::null_mut(),
            });
        }
        // ikinci tur: işaretçileri bağla (borrow checker'a uygun)
        for (i, items) in param_store.iter_mut().enumerate() {
            row_data[i].num_param_items = items.len() as u32;
            row_data[i].p_params = items.as_mut_ptr();
        }
        let mut item = PduUniqueRespIdTableItem {
            item_type: PDU_IT_UNIQUE_RESP_ID_TABLE,
            num_entries: row_data.len() as u32,
            p_unique_data: row_data.as_mut_ptr(),
        };
        let rc = unsafe { f(1, h_cll, &mut item) };
        if rc != 0 {
            return Err(rc);
        }
        Ok(())
    }

    // ---- Kaynak çakışmaları ---------------------------------------------

    pub fn conflicting_resources(&self, h_mod: u32, resource_id: u32) -> Result<Vec<u32>, u32> {
        let Some(f) = self.sym::<FnConflicts>(b"PDUGetConflictingResources\0") else {
            return Err(PDU_ERR_VALUE_NOT_SUPPORTED);
        };
        let mut buf: Vec<PduRscConflictData> =
            vec![PduRscConflictData { h_mod, resource_id }; 8];
        let mut item = PduRscConflictItem {
            item_type: PDU_IT_RSC_CONFLICT,
            num_entries: buf.len() as u32,
            p_rsc_conflict_data: buf.as_mut_ptr(),
        };
        let rc = unsafe { f(h_mod, resource_id, &mut item) };
        if rc != 0 {
            return Err(rc);
        }
        let n = (item.num_entries as usize).min(buf.len());
        let base = if item.p_rsc_conflict_data.is_null() {
            buf.as_ptr()
        } else {
            item.p_rsc_conflict_data
        };
        Ok((0..n).map(|i| unsafe { (*base.add(i)).resource_id }).collect())
    }

    pub fn get_status(&self, handle: u32) -> u32 {
        match self.sym::<FnOneHandle>(b"PDUGetStatus\0") {
            Some(_) => 0, // durum bilgisi şimdilik yalnız "hazır" olarak raporlanır
            None => PDU_ERR_VALUE_NOT_SUPPORTED,
        }
    }

    pub fn last_error(&self) -> (u32, String) {
        let Some(f) = self.sym::<FnGetLastError>(b"PDUGetLastError\0") else {
            return (PDU_ERR_VALUE_NOT_SUPPORTED, "PDUGetLastError yok".into());
        };
        // ISO: PDUGetLastError(hMod, hCLL, pErrorCode, phCoP, pTimestamp, pExtraErrorInfo)
        let mut code = 0u32;
        let mut h_cop = 0u32;
        let mut ts = 0u32;
        let mut extra = 0u32;
        let rc = unsafe { f(1, u32::MAX, &mut code, &mut h_cop, &mut ts, &mut extra) };
        if rc != 0 {
            return (rc, format!("PDUGetLastError rc=0x{rc:04X}"));
        }
        (code, format!("hCoP={h_cop} ts={ts} ek=0x{extra:04X}"))
    }
}

/// Vendor'ın doldurduğu `PDU_PARAM_ITEM`'ı owned değere çevirir.
fn read_param_write(it: &PduParamItem) -> ComParamWrite {
    let dt = it.com_param_data_type;
    let scalar = unsafe { *(it.p_com_param_data as *const u32) };
    let value = match dt {
        pt::BYTEFIELD => {
            let bf = unsafe { &*(it.p_com_param_data as *const PduParamBytefieldData) };
            let n = bf.param_act_len.min(bf.param_max_len) as usize;
            let bytes = if bf.p_data_array.is_null() || n == 0 {
                Vec::new()
            } else {
                unsafe { std::slice::from_raw_parts(bf.p_data_array, n) }.to_vec()
            };
            ParamValue::ByteArray { bytes }
        }
        _ => ParamValue::I32 { value: scalar as i32 },
    };
    ComParamWrite {
        com_param_id: it.com_param_id,
        data_type: dt,
        com_param_class: it.com_param_class,
        value,
    }
}

/// Vendor'dan gelen olay (owned).
#[derive(Debug, Clone)]
pub struct VendorEvent {
    pub h_cop: u32,
    pub item_type: u32,
    pub data: Vec<u8>,
    pub timestamp: u32,
}

fn fmt_ver(v: u32) -> String {
    format!("{}.{}", (v >> 8) & 0xFF, v & 0xFF)
}

unsafe fn cstr(buf: &[c_char]) -> String {
    CStr::from_ptr(buf.as_ptr()).to_string_lossy().into_owned()
}

unsafe fn cstr_opt(p: *mut c_char) -> String {
    if p.is_null() {
        String::new()
    } else {
        CStr::from_ptr(p).to_string_lossy().into_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loading_garbage_fails_cleanly() {
        let mut p = std::env::temp_dir();
        p.push(format!("ut-vendor-{}.dll", std::process::id()));
        std::fs::write(&p, b"not a dll").unwrap();
        assert!(VendorApi::load(&p).is_err());
        let _ = std::fs::remove_file(p);
    }
}
