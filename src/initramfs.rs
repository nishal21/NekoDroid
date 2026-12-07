// ── nekodroid: minimal initramfs builder ───────────────────────────────
//
// Builds an uncompressed "newc" cpio archive the Linux kernel unpacks into
// rootfs, plus a tiny static ARM EABI init program. Lets the emulator prove
// the kernel → userspace path without shipping a third-party root image.

const S_IFDIR: u32 = 0o040000;
const S_IFREG: u32 = 0o100000;
const S_IFCHR: u32 = 0o020000;

/// One archive member.
pub enum CpioEntry<'a> {
    Dir { path: &'a str },
    File { path: &'a str, mode: u32, data: &'a [u8] },
    CharDev { path: &'a str, major: u32, minor: u32 },
}

fn pad4(out: &mut Vec<u8>) {
    while out.len() % 4 != 0 {
        out.push(0);
    }
}

fn push_header(out: &mut Vec<u8>, ino: u32, mode: u32, size: u32, rdev: (u32, u32), name: &str) {
    let fields = [
        ino,
        mode,
        0, // uid
        0, // gid
        if mode & S_IFDIR != 0 { 2 } else { 1 },
        0, // mtime
        size,
        0, // devmajor
        0, // devminor
        rdev.0,
        rdev.1,
        name.len() as u32 + 1,
        0, // check
    ];
    out.extend_from_slice(b"070701");
    for f in fields {
        out.extend_from_slice(format!("{f:08x}").as_bytes());
    }
    out.extend_from_slice(name.as_bytes());
    out.push(0);
    pad4(out);
}

/// Serializes entries as a newc cpio archive terminated by TRAILER!!!.
pub fn build_cpio(entries: &[CpioEntry]) -> Vec<u8> {
    let mut out = Vec::new();
    for (i, entry) in entries.iter().enumerate() {
        let ino = i as u32 + 1;
        match entry {
            CpioEntry::Dir { path } => push_header(&mut out, ino, S_IFDIR | 0o755, 0, (0, 0), path),
            CpioEntry::File { path, mode, data } => {
                push_header(&mut out, ino, S_IFREG | mode, data.len() as u32, (0, 0), path);
                out.extend_from_slice(data);
                pad4(&mut out);
            }
            CpioEntry::CharDev { path, major, minor } => {
                push_header(&mut out, ino, S_IFCHR | 0o600, 0, (*major, *minor), path)
            }
        }
    }
    push_header(&mut out, 0, 0, 0, (0, 0), "TRAILER!!!");
    out
}

const ELF_LOAD_ADDR: u32 = 0x0001_0000;
const ELF_HEADER_SIZE: u32 = 52;
const ELF_PHDR_SIZE: u32 = 32;

/// Static ARM EABI5 ELF: write(1, message), then spin forever (init must not exit).
pub fn hello_init_elf(message: &str) -> Vec<u8> {
    let msg = message.as_bytes();
    assert!(msg.len() <= 255, "message must fit an 8-bit immediate");
    let code: [u32; 6] = [
        0xE3A0_0001,                    // mov r0, #1
        0xE28F_100C,                    // add r1, pc, #12   (→ message)
        0xE3A0_2000 | msg.len() as u32, // mov r2, #len
        0xE3A0_7004,                    // mov r7, #4 (__NR_write)
        0xEF00_0000,                    // svc #0
        0xEAFF_FFFE,                    // b .
    ];
    let code_off = ELF_HEADER_SIZE + ELF_PHDR_SIZE;
    let file_size = code_off + code.len() as u32 * 4 + msg.len() as u32;

    let mut elf = Vec::with_capacity(file_size as usize);
    elf.extend_from_slice(&[0x7F, b'E', b'L', b'F', 1, 1, 1, 0]);
    elf.extend_from_slice(&[0; 8]);
    let half = |v: u16, e: &mut Vec<u8>| e.extend_from_slice(&v.to_le_bytes());
    let word = |v: u32, e: &mut Vec<u8>| e.extend_from_slice(&v.to_le_bytes());
    half(2, &mut elf); // ET_EXEC
    half(40, &mut elf); // EM_ARM
    word(1, &mut elf); // EV_CURRENT
    word(ELF_LOAD_ADDR + code_off, &mut elf); // e_entry
    word(ELF_HEADER_SIZE, &mut elf); // e_phoff
    word(0, &mut elf); // e_shoff
    word(0x0500_0000, &mut elf); // EABI version 5
    half(ELF_HEADER_SIZE as u16, &mut elf);
    half(ELF_PHDR_SIZE as u16, &mut elf);
    half(1, &mut elf); // e_phnum
    half(40, &mut elf); // e_shentsize
    half(0, &mut elf); // e_shnum
    half(0, &mut elf); // e_shstrndx

    word(1, &mut elf); // PT_LOAD
    word(0, &mut elf); // p_offset
    word(ELF_LOAD_ADDR, &mut elf); // p_vaddr
    word(ELF_LOAD_ADDR, &mut elf); // p_paddr
    word(file_size, &mut elf); // p_filesz
    word(file_size, &mut elf); // p_memsz
    word(5, &mut elf); // PF_R | PF_X
    word(0x1000, &mut elf); // p_align

    for insn in code {
        word(insn, &mut elf);
    }
    elf.extend_from_slice(msg);
    elf
}

/// Rootfs with /dev/console and `init` installed at both /init and /bin/sh.
pub fn hello_initramfs(message: &str) -> Vec<u8> {
    let init = hello_init_elf(message);
    build_cpio(&[
        CpioEntry::Dir { path: "dev" },
        CpioEntry::CharDev { path: "dev/console", major: 5, minor: 1 },
        CpioEntry::Dir { path: "bin" },
        CpioEntry::File { path: "bin/sh", mode: 0o755, data: &init },
        CpioEntry::File { path: "init", mode: 0o755, data: &init },
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cpio_headers_are_aligned_and_terminated() {
        let cpio = build_cpio(&[CpioEntry::File { path: "a", mode: 0o644, data: b"xyz" }]);
        assert!(cpio.starts_with(b"070701"));
        assert_eq!(cpio.len() % 4, 0);
        let text = String::from_utf8_lossy(&cpio);
        assert!(text.contains("TRAILER!!!"));
        // filesize field (7th) of the first header
        assert_eq!(&cpio[6 + 6 * 8..6 + 7 * 8], b"00000003");
    }

    #[test]
    fn hello_elf_entry_points_at_code_and_message_follows() {
        let elf = hello_init_elf("hi\n");
        assert_eq!(&elf[0..4], b"\x7FELF");
        let entry = u32::from_le_bytes(elf[24..28].try_into().unwrap());
        assert_eq!(entry, ELF_LOAD_ADDR + 84);
        // add r1, pc, #12 at entry+4 reads pc = entry+12 → message at entry+24
        assert_eq!(&elf[84 + 24..], b"hi\n");
    }
}
