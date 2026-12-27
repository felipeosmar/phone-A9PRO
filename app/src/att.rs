//! Conexão LE direta (soquete L2CAP no canal ATT 4), sem passar pelo bluetoothd.
//!
//! Motivo: a caixa anuncia flags 0x02 (sem "BR/EDR não suportado"), então o BlueZ trata
//! o aparelho como clássico+LE e o `Device1.Connect` tenta uma conexão clássica (page
//! timeout). Abrindo o canal ATT direto o kernel faz a conexão LE.

use std::io;
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const AF_BLUETOOTH: libc::c_int = 31;
const BTPROTO_L2CAP: libc::c_int = 0;
const ATT_CID: u16 = 4;
pub const BDADDR_LE_PUBLIC: u8 = 1;
pub const BDADDR_LE_RANDOM: u8 = 2;

const ATT_ERROR: u8 = 0x01;
const ATT_MTU_REQ: u8 = 0x02;
const ATT_MTU_RSP: u8 = 0x03;
const ATT_FIND_INFO_REQ: u8 = 0x04;
const ATT_READ_BY_TYPE_REQ: u8 = 0x08;
const ATT_READ_BY_GROUP_REQ: u8 = 0x10;
const ATT_WRITE_REQ: u8 = 0x12;
const ATT_NOTIFY: u8 = 0x1B;
const ATT_INDICATE: u8 = 0x1D;
const ATT_CONFIRM: u8 = 0x1E;

#[repr(C)]
struct SockaddrL2 {
    l2_family: libc::sa_family_t,
    l2_psm: u16,
    l2_bdaddr: [u8; 6],
    l2_cid: u16,
    l2_bdaddr_type: u8,
}

struct Fd(libc::c_int);
impl Drop for Fd {
    fn drop(&mut self) {
        unsafe { libc::close(self.0) };
    }
}

fn send(fd: libc::c_int, pdu: &[u8]) -> io::Result<()> {
    let n = unsafe { libc::send(fd, pdu.as_ptr() as *const _, pdu.len(), 0) };
    if n < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

/// Cliente ATT mínimo: um pedido por vez, notificações por um canal.
pub struct Att {
    fd: Arc<Fd>,
    responses: Mutex<Receiver<Vec<u8>>>,
    lock: Mutex<()>,
    pub mtu: usize,
}

pub struct Handles {
    pub value: u16,
    pub cccd: u16,
}

/// `uuid` no formato texto → 16 bytes em ordem de fio (little-endian).
fn uuid_le(uuid: &str) -> [u8; 16] {
    let hex: String = uuid.chars().filter(|c| c.is_ascii_hexdigit()).collect();
    let mut b = [0u8; 16];
    for i in 0..16 {
        b[15 - i] = u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).unwrap_or(0);
    }
    b
}

impl Att {
    /// Conecta ao endereço (texto AA:BB:...) e devolve o cliente e o canal de notificações
    /// (handle, valor). O canal fecha quando a conexão cai.
    pub fn connect(addr: &str, addr_type: u8, timeout: Duration) -> io::Result<(Att, Receiver<(u16, Vec<u8>)>)> {
        let mac = crate::protocol::parse_mac(addr).ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "endereço inválido"))?;
        let mut bd = mac;
        bd.reverse();
        let fd = unsafe { libc::socket(AF_BLUETOOTH, libc::SOCK_SEQPACKET, BTPROTO_L2CAP) };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        let fd = Fd(fd);
        let len = std::mem::size_of::<SockaddrL2>() as libc::socklen_t;
        let local = SockaddrL2 { l2_family: AF_BLUETOOTH as _, l2_psm: 0, l2_bdaddr: [0; 6], l2_cid: ATT_CID.to_le(), l2_bdaddr_type: BDADDR_LE_PUBLIC };
        if unsafe { libc::bind(fd.0, &local as *const _ as *const libc::sockaddr, len) } < 0 {
            return Err(io::Error::last_os_error());
        }
        // O kernel usa o tempo de envio como limite da conexão L2CAP.
        let tv = libc::timeval { tv_sec: timeout.as_secs() as _, tv_usec: 0 };
        unsafe {
            libc::setsockopt(fd.0, libc::SOL_SOCKET, libc::SO_SNDTIMEO, &tv as *const _ as *const _, std::mem::size_of::<libc::timeval>() as _);
        }
        let remote = SockaddrL2 { l2_family: AF_BLUETOOTH as _, l2_psm: 0, l2_bdaddr: bd, l2_cid: ATT_CID.to_le(), l2_bdaddr_type: addr_type };
        if unsafe { libc::connect(fd.0, &remote as *const _ as *const libc::sockaddr, len) } < 0 {
            return Err(io::Error::last_os_error());
        }

        let fd = Arc::new(fd);
        let (rtx, rrx) = channel();
        let (ntx, nrx) = channel();
        let reader = fd.clone();
        std::thread::spawn(move || read_loop(reader, rtx, ntx));
        let mut att = Att { fd, responses: Mutex::new(rrx), lock: Mutex::new(()), mtu: 23 };
        // MTU pedido pelo original: 240 (x1).
        if let Ok(r) = att.request(&[ATT_MTU_REQ, 240, 0]) {
            if r.len() >= 3 && r[0] == ATT_MTU_RSP {
                att.mtu = (u16::from_le_bytes([r[1], r[2]]) as usize).clamp(23, 240);
            }
        }
        Ok((att, nrx))
    }

    fn request(&self, pdu: &[u8]) -> io::Result<Vec<u8>> {
        let _g = self.lock.lock().unwrap();
        let rx = self.responses.lock().unwrap();
        while rx.try_recv().is_ok() {}
        send(self.fd.0, pdu)?;
        match rx.recv_timeout(Duration::from_secs(5)) {
            Ok(r) => Ok(r),
            Err(RecvTimeoutError::Timeout) => Err(io::Error::new(io::ErrorKind::TimedOut, "sem resposta do fone")),
            Err(RecvTimeoutError::Disconnected) => Err(io::Error::new(io::ErrorKind::ConnectionAborted, "conexão perdida")),
        }
    }

    /// Acha o handle do valor e o do "interruptor de notificação" (0x2902) da característica.
    pub fn find(&self, service: &str, characteristic: &str) -> io::Result<Handles> {
        let svc = uuid_le(service);
        let chr = uuid_le(characteristic);
        let not_found = || io::Error::new(io::ErrorKind::NotFound, "serviço de comandos não encontrado");
        // 1) serviços primários
        let mut start = 1u16;
        let mut range = None;
        while range.is_none() {
            let r = self.request(&[ATT_READ_BY_GROUP_REQ, start as u8, (start >> 8) as u8, 0xFF, 0xFF, 0x00, 0x28])?;
            if r.first() != Some(&(ATT_READ_BY_GROUP_REQ + 1)) || r.len() < 2 {
                return Err(not_found());
            }
            let n = r[1] as usize;
            let mut last = 0u16;
            for e in r[2..].chunks(n) {
                if e.len() < 4 {
                    continue;
                }
                let s = u16::from_le_bytes([e[0], e[1]]);
                let end = u16::from_le_bytes([e[2], e[3]]);
                last = end;
                if e.len() == 20 && e[4..20] == svc {
                    range = Some((s, end));
                }
            }
            if last == 0xFFFF || last < start {
                break;
            }
            start = last + 1;
        }
        let (s, e) = range.ok_or_else(not_found)?;
        // 2) características do serviço: (declaração, valor, uuid)
        let mut decls: Vec<(u16, u16, Vec<u8>)> = Vec::new();
        let mut cur = s;
        while cur <= e {
            let r = self.request(&[ATT_READ_BY_TYPE_REQ, cur as u8, (cur >> 8) as u8, e as u8, (e >> 8) as u8, 0x03, 0x28])?;
            if r.first() != Some(&(ATT_READ_BY_TYPE_REQ + 1)) || r.len() < 2 || r[1] < 7 {
                break;
            }
            let n = r[1] as usize;
            let mut last = cur;
            for item in r[2..].chunks(n) {
                if item.len() < 7 {
                    continue;
                }
                let decl = u16::from_le_bytes([item[0], item[1]]);
                let vh = u16::from_le_bytes([item[3], item[4]]);
                decls.push((decl, vh, item[5..].to_vec()));
                last = decl;
            }
            if last >= e || last < cur {
                break;
            }
            cur = last + 1;
        }
        let i = decls.iter().position(|d| d.2 == chr).ok_or_else(not_found)?;
        let value = decls[i].1;
        let next_decl = decls.get(i + 1).map(|d| d.0 - 1).unwrap_or(e);
        // 3) descritor 0x2902 logo depois do valor
        let mut cccd = value + 1;
        let end = next_decl.max(value + 1);
        if let Ok(r) = self.request(&[ATT_FIND_INFO_REQ, (value + 1) as u8, ((value + 1) >> 8) as u8, end as u8, (end >> 8) as u8]) {
            if r.len() >= 2 && r[0] == ATT_FIND_INFO_REQ + 1 && r[1] == 1 {
                for d in r[2..].chunks(4) {
                    if d.len() == 4 && d[2] == 0x02 && d[3] == 0x29 {
                        cccd = u16::from_le_bytes([d[0], d[1]]);
                    }
                }
            }
        }
        Ok(Handles { value, cccd })
    }

    /// Escrita com resposta (ATT Write Request).
    pub fn write(&self, handle: u16, data: &[u8]) -> io::Result<()> {
        let mut pdu = vec![ATT_WRITE_REQ, handle as u8, (handle >> 8) as u8];
        pdu.extend_from_slice(data);
        let r = self.request(&pdu)?;
        if r.first() == Some(&(ATT_WRITE_REQ + 1)) {
            Ok(())
        } else {
            Err(io::Error::other(format!("o fone recusou a escrita (erro ATT {:02X?})", r)))
        }
    }

    pub fn close(&self) {
        unsafe { libc::shutdown(self.fd.0, libc::SHUT_RDWR) };
    }
}

fn read_loop(fd: Arc<Fd>, responses: Sender<Vec<u8>>, notes: Sender<(u16, Vec<u8>)>) {
    let mut buf = vec![0u8; 1024];
    loop {
        let n = unsafe { libc::recv(fd.0, buf.as_mut_ptr() as *mut _, buf.len(), 0) };
        if n <= 0 {
            break;
        }
        let pdu = &buf[..n as usize];
        match pdu[0] {
            ATT_NOTIFY | ATT_INDICATE if pdu.len() >= 3 => {
                if pdu[0] == ATT_INDICATE {
                    let _ = send(fd.0, &[ATT_CONFIRM]);
                }
                let h = u16::from_le_bytes([pdu[1], pdu[2]]);
                if notes.send((h, pdu[3..].to_vec())).is_err() {
                    break;
                }
            }
            ATT_MTU_REQ => {
                let _ = send(fd.0, &[ATT_MTU_RSP, 240, 0]);
            }
            op if op & 0x01 == 1 || op == ATT_ERROR => {
                // respostas têm o bit 0 ligado (0x01 erro, 0x03, 0x05, 0x09, 0x11, 0x13)
                let _ = responses.send(pdu.to_vec());
            }
            op if op & 0x40 == 0 => {
                // pedido do outro lado que não servimos: "pedido não suportado"
                let _ = send(fd.0, &[ATT_ERROR, op, 0, 0, 0x06]);
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn uuid_order() {
        let b = super::uuid_le("0000AA01-D102-E111-9B23-00025B00A5C7");
        assert_eq!(b[0], 0xC7);
        assert_eq!(b[12], 0x01);
        assert_eq!(b[13], 0xAA);
    }
}
