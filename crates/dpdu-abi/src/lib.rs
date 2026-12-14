//! ISO 22900-2 C ABI tipleri — proxy DLL'i, ajan (vendor yükleyici) ve sahte vendor paylaşır.
//!
//! Alan sırası `refs/pdu_api.h` (ISO 22900-2 başlığı) ile birebir; `repr(C)`.

use std::ffi::{c_char, c_void};

pub const PDU_STATUS_NOERROR: u32 = 0x0000_0000;
pub const PDU_ERR_FCT_FAILED: u32 = 0x0000_0001;
pub const PDU_ERR_COMM_PC_TO_VCI_FAILED: u32 = 0x0000_0011;
pub const PDU_ERR_PDUAPI_NOT_CONSTRUCTED: u32 = 0x0000_0020;
pub const PDU_ERR_CLL_NOT_CONNECTED: u32 = 0x0000_0040;
pub const PDU_ERR_INVALID_PARAMETERS: u32 = 0x0000_0050;
pub const PDU_ERR_INVALID_HANDLE: u32 = 0x0000_0060;
pub const PDU_ERR_VALUE_NOT_SUPPORTED: u32 = 0x0000_0061;
pub const PDU_ERR_ID_NOT_SUPPORTED: u32 = 0x0000_0062;
pub const PDU_ERR_COMPARAM_NOT_SUPPORTED: u32 = 0x0000_0063;
pub const PDU_ERR_EVENT_QUEUE_EMPTY: u32 = 0x0000_0071;

pub const PDU_IT_RSC_STATUS: u32 = 0x1100;
pub const PDU_IT_PARAM: u32 = 0x1200;
pub const PDU_IT_RESULT: u32 = 0x1300;
pub const PDU_IT_RSC_ID: u32 = 0x1400;
pub const PDU_IT_MODULE_ID: u32 = 0x1600;

// PDU_OBJT: PDUGetObjectId nesne tipleri (ISO 22900-2)
pub const PDU_OBJT_PROTOCOL: u32 = 0x8021;
pub const PDU_OBJT_BUSTYPE: u32 = 0x8022;
pub const PDU_OBJT_IO_CTRL: u32 = 0x8023;
pub const PDU_OBJT_COMPARAM: u32 = 0x8024;
pub const PDU_OBJT_PINTYPE: u32 = 0x8025;
pub const PDU_OBJT_RESOURCE: u32 = 0x8026;
pub const PDU_IT_UNIQUE_RESP_ID_TABLE: u32 = 0x1700;

pub const PDU_COPT_STARTCOMM: u32 = 0x8001;
pub const PDU_COPT_SENDRECV: u32 = 0x8004;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct PduVersionData {
    pub mvci_part1_standard_version: u32,
    pub mvci_part2_standard_version: u32,
    pub hw_serial_number: u32,
    pub hw_name: [c_char; 64],
    pub hw_version: u32,
    pub hw_date: u32,
    pub hw_interface: u32,
    pub fw_name: [c_char; 64],
    pub fw_version: u32,
    pub fw_date: u32,
    pub vendor_name: [c_char; 64],
    pub pdu_api_sw_name: [c_char; 64],
    pub pdu_api_sw_version: u32,
    pub pdu_api_sw_date: u32,
}

impl Default for PduVersionData {
    fn default() -> Self {
        unsafe { std::mem::zeroed() }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct PduModuleData {
    pub module_type_id: u32,
    pub h_mod: u32,
    pub p_vendor_module_name: *mut c_char,
    pub p_vendor_additional_info: *mut c_char,
    pub module_status: u32,
}

impl Default for PduModuleData {
    fn default() -> Self {
        unsafe { std::mem::zeroed() }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct PduModuleItem {
    pub item_type: u32,
    pub num_entries: u32,
    pub p_module_data: *mut PduModuleData,
}

impl Default for PduModuleItem {
    fn default() -> Self {
        unsafe { std::mem::zeroed() }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct PduRscIdItemData {
    pub h_mod: u32,
    pub num_ids: u32,
    pub p_resource_id_array: *mut u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct PduRscIdItem {
    pub item_type: u32,
    pub num_modules: u32,
    pub p_resource_id_data_array: *mut PduRscIdItemData,
}

impl Default for PduRscIdItem {
    fn default() -> Self {
        unsafe { std::mem::zeroed() }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct PduRscStatusData {
    pub h_mod: u32,
    pub resource_id: u32,
    pub resource_status: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct PduRscStatusItem {
    pub item_type: u32,
    pub num_entries: u32,
    pub p_resource_status_data: *mut PduRscStatusData,
}

impl Default for PduRscStatusItem {
    fn default() -> Self {
        unsafe { std::mem::zeroed() }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct PduPinData {
    pub dlc_pin_number: u32,
    pub dlc_pin_type_id: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct PduRscData {
    pub bus_type_id: u32,
    pub protocol_id: u32,
    pub num_pin_data: u32,
    pub p_dlc_pin_data: *mut PduPinData,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct PduFlagData {
    pub num_flag_bytes: u32,
    pub p_flag_data: *mut u8,
}

impl Default for PduFlagData {
    fn default() -> Self {
        unsafe { std::mem::zeroed() }
    }
}


// ---------------------------------------------------------------------------
// ComPrimitive / sonuç yapıları (pdu_api.h sırasıyla)
// ---------------------------------------------------------------------------

#[repr(C)]
#[derive(Clone, Copy)]
pub struct PduFlagDataRef {
    pub num_flag_bytes: u32,
    pub p_flag_data: *mut u8,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct PduExtraInfo {
    pub num_header_bytes: u32,
    pub num_footer_bytes: u32,
    pub p_header_bytes: *mut u8,
    pub p_footer_bytes: *mut u8,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct PduResultData {
    pub rx_flag: PduFlagData,
    pub unique_resp_identifier: u32,
    pub acceptance_id: u32,
    pub timestamp_flags: PduFlagData,
    pub tx_msg_done_timestamp: u32,
    pub start_msg_timestamp: u32,
    pub p_extra_info: *mut PduExtraInfo,
    pub num_data_bytes: u32,
    pub p_data_bytes: *mut u8,
}

impl Default for PduResultData {
    fn default() -> Self {
        unsafe { std::mem::zeroed() }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct PduExpRespData {
    pub response_type: u32,
    pub acceptance_id: u32,
    pub num_mask_pattern_bytes: u32,
    pub p_mask_data: *mut u8,
    pub p_pattern_data: *mut u8,
    pub num_unique_resp_ids: u32,
    pub p_unique_resp_ids: *mut u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct PduCopCtrlData {
    pub time: u32,
    pub num_send_cycles: i32,
    pub num_receive_cycles: i32,
    pub temp_param_update: u32,
    pub tx_flag: PduFlagData,
    pub num_possible_expected_responses: u32,
    pub p_expected_response_array: *mut PduExpRespData,
}

impl Default for PduCopCtrlData {
    fn default() -> Self {
        unsafe { std::mem::zeroed() }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct PduEventItem {
    pub item_type: u32,
    pub h_cop: u32,
    pub p_cop_tag: *mut c_void,
    pub timestamp: u32,
    pub p_data: *mut c_void,
}

impl Default for PduEventItem {
    fn default() -> Self {
        unsafe { std::mem::zeroed() }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct PduParamBytefieldData {
    pub param_max_len: u32,
    pub param_act_len: u32,
    pub p_data_array: *mut u8,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct PduParamLongfieldData {
    pub param_max_entries: u32,
    pub param_act_entries: u32,
    pub p_data_array: *mut u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct PduParamItem {
    pub item_type: u32,
    pub com_param_id: u32,
    pub com_param_data_type: u32,
    pub com_param_class: u32,
    pub p_com_param_data: *mut c_void,
}

impl Default for PduParamItem {
    fn default() -> Self {
        unsafe { std::mem::zeroed() }
    }
}


#[repr(C)]
#[derive(Clone, Copy)]
pub struct PduParamStructfieldData {
    pub com_param_struct_type: u32,
    pub param_max_entries: u32,
    pub param_act_entries: u32,
    pub p_struct_array: *mut c_void,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct PduEcuUniqueRespData {
    pub unique_resp_identifier: u32,
    pub num_param_items: u32,
    pub p_params: *mut PduParamItem,
}

impl Default for PduEcuUniqueRespData {
    fn default() -> Self {
        unsafe { std::mem::zeroed() }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct PduUniqueRespIdTableItem {
    pub item_type: u32,
    pub num_entries: u32,
    pub p_unique_data: *mut PduEcuUniqueRespData,
}

impl Default for PduUniqueRespIdTableItem {
    fn default() -> Self {
        unsafe { std::mem::zeroed() }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct PduRscConflictData {
    pub h_mod: u32,
    pub resource_id: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct PduRscConflictItem {
    pub item_type: u32,
    pub num_entries: u32,
    pub p_rsc_conflict_data: *mut PduRscConflictData,
}

impl Default for PduRscConflictItem {
    fn default() -> Self {
        unsafe { std::mem::zeroed() }
    }
}

/// ComParam veri tipleri (T_PDU_PT).
pub mod pt {
    pub const UNUM8: u32 = 0x101;
    pub const SNUM8: u32 = 0x102;
    pub const UNUM16: u32 = 0x103;
    pub const SNUM16: u32 = 0x104;
    pub const UNUM32: u32 = 0x105;
    pub const SNUM32: u32 = 0x106;
    pub const BYTEFIELD: u32 = 0x107;
    pub const STRUCTFIELD: u32 = 0x108;
    pub const LONGFIELD: u32 = 0x109;
}

pub const PDU_IT_RSC_CONFLICT: u32 = 0x1500;

#[allow(dead_code)]
pub fn _assert_sizes() {
    let _ = std::mem::size_of::<PduVersionData>();
    let _: *mut c_void = std::ptr::null_mut();
}

/// `char[64]` alanına yazar (NUL sonlandırmalı).
pub fn write_cstr(dst: &mut [c_char], src: &str) {
    let bytes = src.as_bytes();
    let n = bytes.len().min(dst.len().saturating_sub(1));
    for i in 0..n {
        dst[i] = bytes[i] as c_char;
    }
    if !dst.is_empty() {
        dst[n] = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_data_layout_matches_header() {
        // 3×u32 + char[64] + 3×u32 + char[64] + 2×u32 + char[64] + char[64] + 2×u32
        assert_eq!(std::mem::size_of::<PduVersionData>(), 3 * 4 + 64 + 3 * 4 + 64 + 2 * 4 + 64 + 64 + 2 * 4);
        assert_eq!(std::mem::size_of::<PduVersionData>(), 296);
    }

    #[test]
    fn cstr_write_is_bounded() {
        let mut buf = [9 as c_char; 8];
        write_cstr(&mut buf, "abcdefghij");
        assert_eq!(buf[7], 0);
        assert_eq!(buf[0] as u8, b'a');
    }
}
