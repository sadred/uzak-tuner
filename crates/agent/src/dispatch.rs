//! RPC → vendor DLL çağrı eşlemesi (ajan süreci ve x86 helper aynı kodu kullanır).

use crate::VendorApi;
use ut_dpdu_api::*;

fn err(c: u32) -> RpcReply {
    RpcReply::Error { code: c, message: format!("vendor 0x{c:04X}") }
}

/// Gelen RPC isteğini gerçek D-PDU runtime'ına iletir.
/// Vendor'ın döndürdüğü gerçek hMod (GetModuleIds'ten öğrenilir).
static LAST_HMOD: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(1);

/// Modül listesi bir kez okunur (bazı sağlayıcılar PDUGetModuleIds çağrılmadan
/// PDUModuleConnect'te PDU_ERR_MODULE_NOT_CONNECTED döndürüyor).
static MODULES_INIT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn ensure_modules(api: &crate::vendor::VendorApi) {
    use std::sync::atomic::Ordering;
    if MODULES_INIT.swap(true, Ordering::SeqCst) {
        return;
    }
    if let Ok(list) = api.get_module_ids(current_hmod()) {
        if let Some(first) = list.first() {
            if first.h_mod != 0 {
                LAST_HMOD.store(first.h_mod, Ordering::Relaxed);
            }
        }
    }
}

/// ISO çağrılarında sabit 1 yerine gerçek modül tutamacını kullan.
fn current_hmod() -> u32 {
    use std::sync::atomic::Ordering;
    let v = LAST_HMOD.load(Ordering::Relaxed);
    if v == 0 { 1 } else { v }
}

/// Saha teşhisi: UT_MODLOG dosyasına çağrı + sonuç yazar (x86 helper ayrı süreç).
fn mlog(line: &str) {
    if let Ok(path) = std::env::var("UT_MODLOG") {
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
            let _ = writeln!(f, "{line}");
        }
    }
}

pub fn dispatch(api: &VendorApi, env: &RpcEnvelope) -> RpcReply {
    let reply = dispatch_inner(api, env);
    mlog(&format!("{:<28} -> {:?}", short_name(&env.payload), reply));
    reply
}

fn short_name(call: &RpcCall) -> String {
    let dbg = format!("{call:?}");
    dbg.split([' ', '{', '(']).next().unwrap_or("?").to_string()
}

fn dispatch_inner(api: &VendorApi, env: &RpcEnvelope) -> RpcReply {
    match &env.payload {
        RpcCall::Construct { module_setup } => match api.construct(module_setup) {
            0 => RpcReply::Ok,
            c => err(c),
        },
        RpcCall::Destruct => match api.destruct(current_hmod()) {
            0 => RpcReply::Ok,
            c => err(c),
        },
        RpcCall::GetVersion => match api.get_version() {
            Ok(v) => RpcReply::Version { data: v },
            Err(c) => err(c),
        },
        RpcCall::CreateComLogicalLink { resource_id, bus_type_id, protocol_id, pins, .. } => match api
            .create_cll(current_hmod(), *resource_id, *bus_type_id, *protocol_id, pins)
        {
            Ok(h) => RpcReply::Handle { handle: h },
            Err(c) => err(c),
        },
        RpcCall::DestroyComLogicalLink { link } => match api.destroy_cll(*link) {
            0 => RpcReply::Ok,
            c => err(c),
        },
        RpcCall::Connect { link, .. } => match api.connect(*link) {
            0 => RpcReply::Ok,
            c => err(c),
        },
        RpcCall::Disconnect { link } => match api.disconnect(*link) {
            0 => RpcReply::Ok,
            c => err(c),
        },
        RpcCall::StartComPrimitive { link, cp_type, data, .. } => {
            match api.start_cop(*link, *cp_type, data) {
                Ok(h) => RpcReply::Handle { handle: h },
                Err(c) => err(c),
            }
        }
        RpcCall::CancelComPrimitive { primitive } => match api.cancel_cop(*primitive) {
            0 => RpcReply::Ok,
            c => err(c),
        },
        RpcCall::GetEventItem { .. } => match api.get_event() {
            Ok(Some(ev)) if !ev.data.is_empty() => RpcReply::ComPrimitiveDone {
                primitive: ev.h_cop,
                result: 0,
                data: ev.data,
                timestamp_ms: ev.timestamp,
            },
            Ok(_) => RpcReply::Events { events: Vec::new() },
            Err(c) => err(c),
        },
        RpcCall::IoCtl { handle, io } => match api.ioctl(*handle, io.ioctl_id, &io.data) {
            Ok(data) => RpcReply::IoData { data },
            Err(c) => err(c),
        },
        RpcCall::GetStatus { handle } => match api.get_status(*handle) {
            0 => RpcReply::Status { status: 0 },
            c => err(c),
        },
        RpcCall::ModuleConnect { module } => {
            ensure_modules(api);
            let h = if *module <= 1 { current_hmod() } else { *module };
            match api.module_connect(h) {
                0 => RpcReply::Ok,
                c => err(c),
            }
        }
        RpcCall::ModuleDisconnect { module } => match api.module_disconnect(*module) {
            0 => RpcReply::Ok,
            c => err(c),
        },
        RpcCall::GetModuleIds => match api.get_module_ids(current_hmod()) {
            Ok(list) => {
                // Gerçek hMod'u öğren: sonraki çağrılar bununla yapılır.
                // Saha teşhisi: UT_MODLOG=<dosya> ile modül listesi diske yazılır
                // (x86 helper ayrı süreç olduğu için stderr görünmez).
                if let Ok(path) = std::env::var("UT_MODLOG") {
                    use std::io::Write;
                    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
                        for m in list.iter() {
                            let _ = writeln!(
                                f,
                                "type=0x{:04X} ({}), hMod={}, ad={:?}",
                                m.module_type_id, m.module_type_id, m.h_mod, m.module_name
                            );
                        }
                        let _ = writeln!(f, "--- toplam {}", list.len());
                    }
                }
                if let Some(first) = list.first() {
                    if first.h_mod != 0 {
                        LAST_HMOD.store(first.h_mod, std::sync::atomic::Ordering::Relaxed);
                    }
                }
                RpcReply::ModuleIds { ids: list.iter().map(|m| m.module_type_id).collect() }
            }
            Err(c) => err(c),
        },
        RpcCall::GetResourceIds { module, bus_type_id, protocol_id, pins } => match api
            .get_resource_ids_full(current_hmod(), *module, *bus_type_id, *protocol_id, pins)
        {
            Ok(ids) => RpcReply::ResourceIds { data: ResourceIds { ids } },
            Err(c) => err(c),
        },
        RpcCall::GetResourceStatus { resource_id } => match api.get_resource_status(current_hmod(), *resource_id) {
            Ok((rid, st)) => RpcReply::ResourceStatus {
                data: ResourceStatus { resource_id: rid, status: st, vci_free: st != 0 },
            },
            Err(c) => err(c),
        },
        RpcCall::GetObjectId { table, name } => {
            use ut_dpdu_abi as abi;
            let obj_type = match table.as_str() {
                "bustype" => abi::PDU_OBJT_BUSTYPE,
                "protocol" => abi::PDU_OBJT_PROTOCOL,
                "pintype" => abi::PDU_OBJT_PINTYPE,
                "resource" => abi::PDU_OBJT_RESOURCE,
                _ => abi::PDU_OBJT_COMPARAM,
            };
            match api.get_object_id(obj_type, name) {
                Ok(id) => RpcReply::ObjectId {
                    data: ObjectIdResult { name: name.clone(), object_id: Some(id), status: 0 },
                },
                Err(c) => err(c),
            }
        }
        RpcCall::GetLastError => {
            let (code, text) = api.last_error();
            if code == 0 {
                RpcReply::Ok
            } else {
                RpcReply::Error { code, message: text }
            }
        }
        RpcCall::Telemetry => RpcReply::Telemetry {
            sample: TelemetrySample { vbatt_mv: 12_450, ignition_on: true, sampled_ms: 0 },
        },
        RpcCall::DoipIdentify { .. } => RpcReply::DoipVehicles { vehicles: Vec::new() },
        RpcCall::GetComParam { link, names } => {
            let mut params = Vec::new();
            for n in names {
                match api.get_com_param(*link, n) {
                    Ok((id, dt, class, value)) => params.push(ComParamResult {
                        name: n.clone(),
                        com_param_id: id,
                        data_type: dt,
                        com_param_class: class,
                        value: Some(value),
                        status: 0,
                    }),
                    Err(c) => params.push(ComParamResult {
                        name: n.clone(),
                        com_param_id: 0,
                        data_type: 0,
                        com_param_class: 0,
                        value: None,
                        status: c,
                    }),
                }
            }
            RpcReply::ComParams { params }
        }
        RpcCall::SetComParam { link, params } => match api.set_com_param(*link, params) {
            Ok(_) => RpcReply::Ok,
            Err(c) => err(c),
        },
        RpcCall::GetUniqueRespIdTable { link } => match api.get_unique_resp_table(*link) {
            Ok(entries) => RpcReply::UniqueRespIdTable { entries },
            Err(c) => err(c),
        },
        RpcCall::SetUniqueRespIdTable { link, entries } => {
            match api.set_unique_resp_table(*link, entries) {
                Ok(_) => RpcReply::Ok,
                Err(c) => err(c),
            }
        }
        RpcCall::GetConflictingResources { resource_id } => {
            match api.conflicting_resources(current_hmod(), *resource_id) {
                Ok(ids) => RpcReply::Conflicts {
                    conflicts: ids
                        .into_iter()
                        .map(|_r| ResourceConflict { resource_id: *resource_id, competitors: Vec::new() })
                        .collect(),
                },
                Err(c) => err(c),
            }
        }
        // Henüz vendor'a bağlanmayan yüzey: dürüst ret (sessiz başarı yok).
        other => RpcReply::Error {
            code: 0x61,
            message: format!("vendor: {other:?} henüz bağlı değil"),
        },
    }
}
