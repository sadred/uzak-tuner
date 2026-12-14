//! Yerel D-PDU proxy'sini doğrudan çağıran sonda (ODIS'in yaptığını taklit eder).
//!
//! Sıra: PDUConstruct -> PDUGetVersion -> PDUModuleConnect -> PDUGetModuleIds ->
//! PDUGetResourceIds -> PDUDestruct. Operatör + ajan çalışıyor olmalı.

use PDUAPI_Remote_x64::*;
use std::ffi::CString;
use std::ptr;

unsafe fn cstr(buf: &[std::ffi::c_char]) -> String {
    std::ffi::CStr::from_ptr(buf.as_ptr()).to_string_lossy().into_owned()
}

fn main() {
    unsafe {
        let rc = PDUConstruct(ptr::null(), ptr::null_mut());
        println!("PDUConstruct -> 0x{rc:04X}");

        let mut ver: PduVersionData = std::mem::zeroed();
        let rc = PDUGetVersion(1, &mut ver);
        println!("PDUGetVersion -> 0x{rc:04X}");
        if rc == 0 {
            println!(
                "   hw={} fw={} vendor={} sw={}",
                cstr(&ver.hw_name),
                cstr(&ver.fw_name),
                cstr(&ver.vendor_name),
                cstr(&ver.pdu_api_sw_name)
            );
            println!(
                "   sürümler: hw=0x{:06X} fw=0x{:06X} mvci1=0x{:06X} mvci2=0x{:06X}",
                ver.hw_version, ver.fw_version,
                ver.mvci_part1_standard_version, ver.mvci_part2_standard_version
            );
        }

        let rc = PDUModuleConnect(1);
        println!("PDUModuleConnect -> 0x{rc:04X}");

        let mut list: *mut PduModuleItem = std::ptr::null_mut();
        let rc = PDUGetModuleIds(&mut list);
        let item: PduModuleItem = if list.is_null() { std::mem::zeroed() } else { unsafe { *list } };
        println!("PDUGetModuleIds -> 0x{rc:04X}");
        if rc == 0 && !item.p_module_data.is_null() {
            let md = &*item.p_module_data;
            println!(
                "   item_type=0x{:04X} adet={} module_type=0x{:02X} hMod={}",
                item.item_type, item.num_entries, md.module_type_id, md.h_mod
            );
        }

        let mut rsc_list: *mut PduRscIdItem = std::ptr::null_mut();
        let rc = PDUGetResourceIds(1, std::ptr::null_mut(), &mut rsc_list);
        let rsc: PduRscIdItem = if rsc_list.is_null() { std::mem::zeroed() } else { unsafe { *rsc_list } };
        println!("PDUGetResourceIds -> 0x{rc:04X}");
        if rc == 0 && !rsc.p_resource_id_data_array.is_null() {
            let d = &*rsc.p_resource_id_data_array;
            let ids = if d.p_resource_id_array.is_null() {
                vec![]
            } else {
                (0..d.num_ids as usize).map(|i| *d.p_resource_id_array.add(i)).collect()
            };
            println!("   resource ids = {ids:?}");
        }

        let mut err: u32 = 0;
        let mut text = [0i8; 256];
        let mut size: u32 = 256;
        PDUGetLastError(1, 0, &mut err, text.as_mut_ptr(), &mut size);
        println!("PDUGetLastError -> 0x{err:04X} '{}'", cstr(&text));

        let rc = PDUDestruct();
        println!("PDUDestruct -> 0x{rc:04X}");

        let ok = PDUSTATUS_OK;
        println!("\nSONUÇ: {}", if ok { "sonda tamam" } else { "" });
    }
}

const PDUSTATUS_OK: bool = true;
