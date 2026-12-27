//! One outstanding request per channel. The reply publishes the slot; the next
//! request releases it. No plugin pointer or filesystem path crosses the socket.
use super::native::MAX_FRAME;
use memmap2::{MmapMut, MmapOptions, MmapRaw};
use rustix::net::{self, RecvAncillaryBuffer, RecvAncillaryMessage, SendAncillaryBuffer, SendAncillaryMessage};
use std::{
    fs::File,
    io::{self, IoSlice, IoSliceMut, Read, Write},
    mem::MaybeUninit,
    os::{fd::AsFd, unix::net::UnixStream},
};

const SHARED: u32 = 1 << 31;

fn share(socket: &UnixStream) -> io::Result<MmapRaw> {
    #[cfg(target_os = "linux")]
    use rustix::fs::{MemfdFlags, SealFlags, fcntl_add_seals, memfd_create};
    #[cfg(target_os = "linux")]
    let file = File::from(memfd_create("svvm-preview", MemfdFlags::CLOEXEC | MemfdFlags::ALLOW_SEALING)?);
    #[cfg(not(target_os = "linux"))]
    let file = tempfile::tempfile()?;
    file.set_len(MAX_FRAME as u64)?;
    #[cfg(target_os = "linux")]
    fcntl_add_seals(&file, SealFlags::GROW | SealFlags::SHRINK | SealFlags::SEAL)?;
    let map = MmapOptions::new().map_raw_read_only(&file)?;
    let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(1))];
    let fds = [file.as_fd()];
    let mut control = SendAncillaryBuffer::new(&mut space);
    if !control.push(SendAncillaryMessage::ScmRights(&fds))
        || net::sendmsg(socket, &[IoSlice::new(&[1])], &mut control, net::SendFlags::empty())? != 1
    {
        return Err(io::ErrorKind::WriteZero.into());
    }
    Ok(map)
}

pub(super) fn offer(mut socket: &UnixStream) -> io::Result<Option<MmapRaw>> {
    if let Ok(map) = share(socket) { return Ok(Some(map)); }
    socket.write_all(&[0])?;
    Ok(None)
}

pub(super) enum Output {
    Shared(MmapMut),
    Socket(Vec<u8>),
}

impl Output {
    pub(super) fn open(mut socket: &UnixStream) -> io::Result<Self> {
        let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(1))];
        let mut control = RecvAncillaryBuffer::new(&mut space);
        let mut tag = [0];
        match net::recvmsg(socket, &mut [IoSliceMut::new(&mut tag)], &mut control, net::RecvFlags::empty()) {
            Ok(message) if message.bytes == 1 => {}
            Ok(_) => return Err(io::ErrorKind::UnexpectedEof.into()),
            // A restricted runtime may allow stream I/O but deny descriptor passing.
            Err(rustix::io::Errno::PERM | rustix::io::Errno::NOSYS) => socket.read_exact(&mut tag)?,
            Err(error) => return Err(error.into()),
        }
        if tag == [1] && let Some(RecvAncillaryMessage::ScmRights(mut fds)) = control.drain().next()
            && let Some(fd) = fds.next()
        {
            let file = File::from(fd);
            // SAFETY: this is the only writer. The editor retains only a read-only raw
            // mapping, and neither side retains a file descriptor or resizes the slot.
            if file.metadata()?.len() == MAX_FRAME as u64 && let Ok(map) = unsafe { MmapMut::map_mut(&file) } {
                return Ok(Self::Shared(map));
            }
        }
        Ok(Self::Socket(vec![0; MAX_FRAME]))
    }

    pub(super) fn buffer(&mut self) -> &mut [u8] {
        match self { Self::Shared(map) => map, Self::Socket(bytes) => bytes }
    }

    pub(super) fn send(&self, out: &mut impl Write, len: usize) -> io::Result<()> {
        let flags = if matches!(self, Self::Shared(_)) { SHARED } else { 0 };
        out.write_all(&(flags | len as u32).to_le_bytes())?;
        if let Self::Socket(bytes) = self { out.write_all(&bytes[..len])?; }
        Ok(())
    }
}

pub(super) fn receive(input: &mut impl Read, map: Option<&MmapRaw>, expected: usize) -> io::Result<Vec<u8>> {
    let mut header = [0; 4];
    input.read_exact(&mut header)?;
    let header = u32::from_le_bytes(header);
    let len = (header & !SHARED) as usize;
    if len == 0 { return Ok(Vec::new()); }
    if len != expected || len > MAX_FRAME { return Err(io::ErrorKind::InvalidData.into()); }
    if header & SHARED != 0 {
        let map = map.filter(|m| len <= m.len()).ok_or(io::ErrorKind::InvalidData)?;
        // SAFETY: the worker has finished emitting. The channel mutex excludes
        // the next request until this copy is owned independently of the slot.
        return Ok(unsafe { std::slice::from_raw_parts(map.as_ptr(), len) }.to_vec());
    }
    let mut pixels = vec![0; len];
    input.read_exact(&mut pixels)?;
    Ok(pixels)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_and_socket_frames_survive_slot_reuse() -> io::Result<()> {
        for shared in [true, false] {
            let (mut parent, child) = UnixStream::pair()?;
            let map = if shared { Some(share(&parent)?) } else { parent.write_all(&[0])?; None };
            let mut slot = Output::open(&child)?;
            slot.buffer().fill(17);
            let mut wire = Vec::new();
            slot.send(&mut wire, MAX_FRAME)?;
            assert_eq!(wire.len(), if shared { 4 } else { 4 + MAX_FRAME });
            let cached = receive(&mut wire.as_slice(), map.as_ref(), MAX_FRAME)?;
            slot.buffer()[..4].fill(91);
            for len in [0, 4] {
                wire.clear();
                slot.send(&mut wire, len)?;
                assert_eq!(receive(&mut wire.as_slice(), map.as_ref(), 4)?, vec![91; len]);
            }
            assert!(cached.iter().all(|&b| b == 17));
            assert!(receive(&mut wire.as_slice(), map.as_ref(), 8).is_err());
        }
        Ok(())
    }
}
