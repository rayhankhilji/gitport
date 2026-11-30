//! A seccomp-BPF deny list for the bubblewrap backend.
//!
//! bwrap loads this classic-BPF program (`--seccomp <fd>`) right before exec'ing the tool. Denied
//! syscalls fail with EPERM instead of killing the process, so well-behaved tools that merely probe
//! (e.g. for io_uring) fall back gracefully. The list targets kernel attack surface and
//! cross-process/namespace escapes, in the spirit of Docker's and Flatpak's defaults.
//! Syscall numbers were checked against the kernel UAPI headers for both architectures.

/// (name, x86_64 number, aarch64 number); `None` = syscall doesn't exist on that arch.
const DENY: &[(&str, Option<u32>, Option<u32>)] = &[
    ("ptrace", Some(101), Some(117)),
    ("process_vm_readv", Some(310), Some(270)),
    ("process_vm_writev", Some(311), Some(271)),
    ("mount", Some(165), Some(40)),
    ("umount2", Some(166), Some(39)),
    ("pivot_root", Some(155), Some(41)),
    ("open_tree", Some(428), Some(428)),
    ("move_mount", Some(429), Some(429)),
    ("fsopen", Some(430), Some(430)),
    ("fsconfig", Some(431), Some(431)),
    ("fsmount", Some(432), Some(432)),
    ("fspick", Some(433), Some(433)),
    ("mount_setattr", Some(442), Some(442)),
    ("unshare", Some(272), Some(97)),
    ("setns", Some(308), Some(268)),
    ("swapon", Some(167), Some(224)),
    ("swapoff", Some(168), Some(225)),
    ("reboot", Some(169), Some(142)),
    ("sethostname", Some(170), Some(161)),
    ("setdomainname", Some(171), Some(162)),
    ("init_module", Some(175), Some(105)),
    ("finit_module", Some(313), Some(273)),
    ("delete_module", Some(176), Some(106)),
    ("kexec_load", Some(246), Some(104)),
    ("kexec_file_load", Some(320), Some(294)),
    ("acct", Some(163), Some(89)),
    ("bpf", Some(321), Some(280)),
    ("perf_event_open", Some(298), Some(241)),
    ("userfaultfd", Some(323), Some(282)),
    ("keyctl", Some(250), Some(219)),
    ("add_key", Some(248), Some(217)),
    ("request_key", Some(249), Some(218)),
    ("open_by_handle_at", Some(304), Some(265)),
    ("name_to_handle_at", Some(303), Some(264)),
    ("lookup_dcookie", Some(212), Some(18)),
    ("quotactl", Some(179), Some(60)),
    ("fanotify_init", Some(300), Some(262)),
    ("settimeofday", Some(164), Some(170)),
    ("clock_settime", Some(227), Some(112)),
    ("adjtimex", Some(159), Some(171)),
    ("clock_adjtime", Some(305), Some(266)),
    ("vhangup", Some(153), Some(58)),
    ("syslog", Some(103), Some(116)),
    ("io_uring_setup", Some(425), Some(425)),
    ("io_uring_enter", Some(426), Some(426)),
    ("io_uring_register", Some(427), Some(427)),
    ("iopl", Some(172), None),
    ("ioperm", Some(173), None),
    ("uselib", Some(134), None),
];

const AUDIT_ARCH_X86_64: u32 = 0xc000_003e;
const AUDIT_ARCH_AARCH64: u32 = 0xc000_00b7;
const LD_W_ABS: u16 = 0x20; // BPF_LD | BPF_W | BPF_ABS
const JEQ_K: u16 = 0x15; // BPF_JMP | BPF_JEQ | BPF_K
const JGE_K: u16 = 0x35; // BPF_JMP | BPF_JGE | BPF_K
const RET_K: u16 = 0x06; // BPF_RET | BPF_K
const RET_ALLOW: u32 = 0x7fff_0000;
const RET_EPERM: u32 = 0x0005_0000 | 1; // SECCOMP_RET_ERRNO | EPERM
const X32_SYSCALL_BIT: u32 = 0x4000_0000;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Arch {
    X86_64,
    Aarch64,
}

impl Arch {
    pub fn host() -> Option<Arch> {
        if cfg!(target_arch = "x86_64") {
            Some(Arch::X86_64)
        } else if cfg!(target_arch = "aarch64") {
            Some(Arch::Aarch64)
        } else {
            None
        }
    }
}

pub fn denied_names() -> Vec<&'static str> {
    DENY.iter().map(|d| d.0).collect()
}

/// Build the BPF program as raw `struct sock_filter` bytes (8 bytes per instruction, native LE).
pub fn program(arch: Arch) -> Vec<u8> {
    let (audit, nrs): (u32, Vec<u32>) = match arch {
        Arch::X86_64 => (AUDIT_ARCH_X86_64, DENY.iter().filter_map(|d| d.1).collect()),
        Arch::Aarch64 => (
            AUDIT_ARCH_AARCH64,
            DENY.iter().filter_map(|d| d.2).collect(),
        ),
    };
    let mut ins: Vec<(u16, u8, u8, u32)> = vec![];
    // Wrong architecture (e.g. 32-bit compat syscalls, which would bypass the numbers below): deny.
    ins.push((LD_W_ABS, 0, 0, 4)); // seccomp_data.arch
    ins.push((JEQ_K, 1, 0, audit));
    ins.push((RET_K, 0, 0, RET_EPERM));
    ins.push((LD_W_ABS, 0, 0, 0)); // seccomp_data.nr
    if arch == Arch::X86_64 {
        // x32 ABI syscalls carry bit 30; deny them wholesale.
        ins.push((JGE_K, 0, 1, X32_SYSCALL_BIT));
        ins.push((RET_K, 0, 0, RET_EPERM));
    }
    let first = ins.len();
    let n = nrs.len();
    // Layout: [jeq_0 .. jeq_{n-1}] [ret allow] [ret eperm]
    for (i, nr) in nrs.iter().enumerate() {
        let jt = (n - i) as u8; // jump to the EPERM return
        ins.push((JEQ_K, jt, 0, *nr));
        debug_assert_eq!(ins.len() - 1, first + i);
    }
    ins.push((RET_K, 0, 0, RET_ALLOW));
    ins.push((RET_K, 0, 0, RET_EPERM));
    let mut out = Vec::with_capacity(ins.len() * 8);
    for (code, jt, jf, k) in ins {
        out.extend_from_slice(&code.to_le_bytes());
        out.push(jt);
        out.push(jf);
        out.extend_from_slice(&k.to_le_bytes());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Tiny classic-BPF interpreter covering the opcodes we emit, to test the jump arithmetic.
    fn eval(prog: &[u8], arch: u32, nr: u32) -> u32 {
        let ins: Vec<(u16, u8, u8, u32)> = prog
            .chunks(8)
            .map(|c| {
                (
                    u16::from_le_bytes([c[0], c[1]]),
                    c[2],
                    c[3],
                    u32::from_le_bytes([c[4], c[5], c[6], c[7]]),
                )
            })
            .collect();
        let (mut pc, mut acc) = (0usize, 0u32);
        loop {
            let (code, jt, jf, k) = ins[pc];
            pc += 1;
            match code {
                LD_W_ABS => acc = if k == 4 { arch } else { nr },
                JEQ_K => pc += if acc == k { jt } else { jf } as usize,
                JGE_K => pc += if acc >= k { jt } else { jf } as usize,
                RET_K => return k,
                _ => panic!("unexpected opcode {code:#x}"),
            }
        }
    }

    #[test]
    fn denies_listed_allows_rest() {
        for arch in [Arch::X86_64, Arch::Aarch64] {
            let (audit, col): (u32, fn(&(&str, Option<u32>, Option<u32>)) -> Option<u32>) =
                match arch {
                    Arch::X86_64 => (AUDIT_ARCH_X86_64, |d| d.1),
                    Arch::Aarch64 => (AUDIT_ARCH_AARCH64, |d| d.2),
                };
            let p = program(arch);
            for d in DENY {
                if let Some(nr) = col(d) {
                    assert_eq!(eval(&p, audit, nr), RET_EPERM, "{arch:?} {}", d.0);
                }
            }
            // read, write, openat, execve on x86_64 / aarch64 must pass
            let allowed: &[u32] = if arch == Arch::X86_64 {
                &[0, 1, 257, 59]
            } else {
                &[63, 64, 56, 221]
            };
            for nr in allowed {
                assert_eq!(eval(&p, audit, *nr), RET_ALLOW, "{arch:?} nr {nr}");
            }
            assert_eq!(eval(&p, 0x4000_0003, 0), RET_EPERM, "foreign arch denied");
            assert!(p.len() / 8 < 255);
        }
        let p = program(Arch::X86_64);
        assert_eq!(
            eval(&p, AUDIT_ARCH_X86_64, X32_SYSCALL_BIT | 1),
            RET_EPERM,
            "x32 denied"
        );
    }
}
