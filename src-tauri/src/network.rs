//! Адреса компьютера в домашней сети — подсказка, что вписать в телефон для сервера библиотеки
//! (crate::server), — и проверка, не общественная ли сеть Windows: в общественной сети (кафе,
//! гостиница) другие устройства чужие, и брандмауэр Windows обычно не пускает их к программе.

use std::net::Ipv4Addr;

use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Address {
    /// «192.168.1.5».
    pub address: String,
    /// Имя подключения в Windows («Беспроводная сеть»).
    pub adapter: String,
    /// Сеть отмечена в Windows как общественная.
    pub public: bool,
}

/// Подключения со шлюзом (обычно Wi-Fi или кабель к роутеру) — первыми, затем по метрике.
pub fn addresses() -> Vec<Address> {
    let mut adapters = imp::adapters();
    adapters.sort_by_key(|a| (!a.gateway, a.metric));
    let public = if adapters.is_empty() {
        Vec::new()
    } else {
        imp::public_adapters()
    };
    adapters
        .into_iter()
        .flat_map(|a| {
            let is_public = public.iter().any(|g| g.eq_ignore_ascii_case(&a.guid));
            a.addresses.into_iter().map(move |ip| Address {
                address: ip.to_string(),
                adapter: a.name.clone(),
                public: is_public,
            })
        })
        .collect()
}

/// Подключение Windows.
struct Adapter {
    /// GUID адаптера без фигурных скобок.
    guid: String,
    name: String,
    gateway: bool,
    metric: u32,
    /// Адреса частных сетей (10/8, 172.16/12, 192.168/16).
    addresses: Vec<Ipv4Addr>,
}

#[cfg(windows)]
mod imp {
    use std::net::Ipv4Addr;

    use windows::Win32::NetworkManagement::IpHelper::{
        GAA_FLAG_INCLUDE_GATEWAYS, GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_DNS_SERVER,
        GAA_FLAG_SKIP_MULTICAST, GET_ADAPTERS_ADDRESSES_FLAGS, GetAdaptersAddresses,
        IF_TYPE_SOFTWARE_LOOPBACK, IP_ADAPTER_ADDRESSES_LH,
    };
    use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;
    use windows::Win32::Networking::NetworkListManager::{
        INetworkListManager, NLM_NETWORK_CATEGORY_PUBLIC, NetworkListManager,
    };
    use windows::Win32::Networking::WinSock::{AF_INET, SOCKADDR_IN};
    use windows::Win32::System::Com::{
        CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
    };
    use windows::core::GUID;

    use super::Adapter;

    const NO_ERROR: u32 = 0;
    const ERROR_BUFFER_OVERFLOW: u32 = 111;

    pub(super) fn adapters() -> Vec<Adapter> {
        let flags = GET_ADAPTERS_ADDRESSES_FLAGS(
            GAA_FLAG_SKIP_ANYCAST.0
                | GAA_FLAG_SKIP_MULTICAST.0
                | GAA_FLAG_SKIP_DNS_SERVER.0
                | GAA_FLAG_INCLUDE_GATEWAYS.0,
        );
        let mut size: u32 = 16 * 1024;
        // u64 — выравнивание структур.
        let mut buffer: Vec<u64> = Vec::new();
        let mut done = false;
        for _ in 0..3 {
            buffer = vec![0; (size as usize).div_ceil(8)];
            // SAFETY: буфер на size байт, выровнен по 8.
            let result = unsafe {
                GetAdaptersAddresses(
                    u32::from(AF_INET.0),
                    flags,
                    None,
                    Some(buffer.as_mut_ptr().cast()),
                    &raw mut size,
                )
            };
            match result {
                NO_ERROR => {
                    done = true;
                    break;
                }
                ERROR_BUFFER_OVERFLOW => {}
                _ => return Vec::new(),
            }
        }
        if !done {
            return Vec::new();
        }
        let mut adapters = Vec::new();
        let mut next = buffer.as_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
        while !next.is_null() {
            // SAFETY: список, заполненный GetAdaptersAddresses, живёт вместе с buffer.
            let a = unsafe { &*next };
            next = a.Next;
            if a.OperStatus != IfOperStatusUp || a.IfType == IF_TYPE_SOFTWARE_LOOPBACK {
                continue;
            }
            let mut addresses = Vec::new();
            let mut unicast = a.FirstUnicastAddress;
            while !unicast.is_null() {
                // SAFETY: элементы того же списка.
                let u = unsafe { &*unicast };
                unicast = u.Next;
                let sockaddr = u.Address.lpSockaddr;
                // SAFETY: адрес IPv4 (sa_family = AF_INET) — это SOCKADDR_IN.
                if !sockaddr.is_null() && unsafe { (*sockaddr).sa_family } == AF_INET {
                    let sin = unsafe { &*sockaddr.cast::<SOCKADDR_IN>() };
                    let ip = Ipv4Addr::from(unsafe { sin.sin_addr.S_un.S_addr }.to_ne_bytes());
                    if ip.is_private() {
                        addresses.push(ip);
                    }
                }
            }
            if addresses.is_empty() {
                continue;
            }
            // SAFETY: строки из того же списка.
            let guid = unsafe { a.AdapterName.to_string() }.unwrap_or_default();
            let name = unsafe { a.FriendlyName.to_string() }.unwrap_or_default();
            adapters.push(Adapter {
                guid: guid.trim_matches(['{', '}']).to_string(),
                name,
                gateway: !a.FirstGatewayAddress.is_null(),
                metric: a.Ipv4Metric,
                addresses,
            });
        }
        adapters
    }

    fn guid_text(g: &GUID) -> String {
        format!(
            "{:08X}-{:04X}-{:04X}-{:02X}{:02X}-{:02X}{:02X}{:02X}{:02X}{:02X}{:02X}",
            g.data1,
            g.data2,
            g.data3,
            g.data4[0],
            g.data4[1],
            g.data4[2],
            g.data4[3],
            g.data4[4],
            g.data4[5],
            g.data4[6],
            g.data4[7]
        )
    }

    /// GUID адаптеров, подключённых к общественным сетям (Network List Manager). COM — в своём
    /// потоке: у потоков Tauri своя модель COM.
    pub(super) fn public_adapters() -> Vec<String> {
        let worker = std::thread::Builder::new()
            .name("network".into())
            .spawn(|| {
                // SAFETY: COM этого потока, CoUninitialize — после освобождения всех объектов.
                unsafe {
                    if CoInitializeEx(None, COINIT_MULTITHREADED).is_err() {
                        return Vec::new();
                    }
                    let found = list_public().unwrap_or_default();
                    CoUninitialize();
                    found
                }
            });
        worker.ok().and_then(|t| t.join().ok()).unwrap_or_default()
    }

    unsafe fn list_public() -> windows::core::Result<Vec<String>> {
        let mut found = Vec::new();
        // SAFETY: вызовы COM в потоке с CoInitializeEx.
        unsafe {
            let manager: INetworkListManager =
                CoCreateInstance(&NetworkListManager, None, CLSCTX_ALL)?;
            let connections = manager.GetNetworkConnections()?;
            loop {
                let mut slot = [None];
                let mut fetched = 0u32;
                connections.Next(&mut slot, Some(&raw mut fetched))?;
                let Some(connection) = slot[0].take().filter(|_| fetched > 0) else {
                    break;
                };
                let public = connection
                    .GetNetwork()
                    .and_then(|n| n.GetCategory())
                    .is_ok_and(|c| c == NLM_NETWORK_CATEGORY_PUBLIC);
                if public && let Ok(id) = connection.GetAdapterId() {
                    found.push(guid_text(&id));
                }
            }
        }
        Ok(found)
    }
}

#[cfg(not(windows))]
mod imp {
    use super::Adapter;

    pub(super) fn adapters() -> Vec<Adapter> {
        Vec::new()
    }

    pub(super) fn public_adapters() -> Vec<String> {
        Vec::new()
    }
}
