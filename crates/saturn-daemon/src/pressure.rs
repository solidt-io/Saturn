//! Linux severe host warnings based on T3 Code HostResources.ts (MIT, LICENSE-T3).
//! Process names, command lines and PIDs stay on the host.
use saturn_base::protocol::{HostPressure, MachineStats, PressureThread};
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::Path,
    time::{Duration, Instant},
};

fn psi(text: &str, kind: &str) -> Option<f64> {
    let mut fields = text
        .lines()
        .find(|line| line.split_whitespace().next() == Some(kind))?
        .split_whitespace();
    fields.find_map(|f| f.strip_prefix("avg10="))?.parse().ok()
}

fn disk_low(path: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let Ok(path) = std::ffi::CString::new(path.as_os_str().as_bytes()) else {
        return false;
    };
    let mut stat = std::mem::MaybeUninit::uninit();
    // SAFETY: path is a NUL-terminated string and statvfs initializes stat on success.
    let stats = unsafe {
        if libc::statvfs(path.as_ptr(), stat.as_mut_ptr()) != 0 {
            return false;
        }
        stat.assume_init()
    };
    (stats.f_bavail as u128) * (stats.f_frsize as u128) < 5 * 1024 * 1024 * 1024
        && (stats.f_bavail as u128) * 20 < (stats.f_blocks as u128)
}

fn levels(cpu: f64, free: f64, waiting: [f64; 3]) -> HostPressure {
    HostPressure {
        cpu: cpu > 90.0 && waiting[0] >= 60.0,
        memory: free < 0.10 && waiting[1] >= 10.0,
        io: waiting[2] >= 30.0,
        ..Default::default()
    }
}

pub fn sample(
    m: &MachineStats,
    path: &Path,
    roots: impl FnOnce() -> Vec<(String, u32)>,
) -> HostPressure {
    if !cfg!(target_os = "linux") {
        return HostPressure::default();
    }
    let avg = |name: &str, kind: &str| {
        fs::read_to_string(format!("/proc/pressure/{name}"))
            .ok()
            .and_then(|v| psi(&v, kind))
            .unwrap_or_default()
    };
    let mut out = levels(
        m.cpu,
        m.mem_total.saturating_sub(m.mem_used) as f64 / m.mem_total.max(1) as f64,
        [avg("cpu", "some"), avg("memory", "full"), avg("io", "full")],
    );
    out.disk = disk_low(path);
    if !out.cpu && !out.memory {
        return out;
    }
    let roots = roots();
    if roots.is_empty() {
        return out;
    }
    let start = Instant::now();
    let initial = processes(&roots);
    let next = if out.cpu {
        std::thread::sleep(Duration::from_millis(200));
        processes(&roots)
    } else {
        initial.clone()
    };
    let elapsed = start.elapsed().as_secs_f64();
    // SAFETY: sysconf takes a POSIX constant and no pointers.
    let (ticks, page) = unsafe {
        (
            libc::sysconf(libc::_SC_CLK_TCK),
            libc::sysconf(libc::_SC_PAGESIZE),
        )
    };
    if ticks <= 0 || page <= 0 {
        return out;
    }
    let mut rows: HashMap<String, PressureThread> = HashMap::new();
    for (key, (id, time, pages)) in next {
        let entry = rows.entry(id.clone()).or_insert_with(|| PressureThread {
            session_id: id,
            rss: 0,
            cpu: 0.0,
        });
        entry.rss += pages * page as u64;
        if out.cpu
            && let Some((_, prev, _)) = initial.get(&key)
        {
            entry.cpu += 100.0 * time.saturating_sub(*prev) as f64 / ticks as f64 / elapsed;
        }
    }
    out.threads = rows
        .into_values()
        .filter(|t| {
            if out.memory {
                t.rss >= 128 * 1024 * 1024
            } else {
                t.cpu >= 10.0
            }
        })
        .collect();
    out.threads.sort_by(|a, b| {
        if out.memory {
            b.rss.cmp(&a.rss)
        } else {
            b.cpu.total_cmp(&a.cpu)
        }
    });
    out.threads.truncate(3);
    out
}

// Key by PID and process start time. Attribute descendants to their closest session root.
fn processes(roots: &[(String, u32)]) -> HashMap<(i32, u64), (String, u64, u64)> {
    let roots: HashMap<_, _> = roots.iter().map(|(id, pid)| (*pid as i32, id)).collect();
    let all = saturn_chat::detect::session_procs(roots.keys().copied());
    all.values()
        .filter_map(|p| {
            let mut at = p.pid;
            let mut seen = HashSet::new();
            while !roots.contains_key(&at) {
                if !seen.insert(at) {
                    return None;
                }
                at = all.get(&at)?.ppid;
            }
            let stat = fs::read_to_string(format!("/proc/{}/stat", p.pid)).ok()?;
            let data: Vec<_> = stat.rsplit_once(')')?.1.split_whitespace().collect();
            if data.get(19)?.parse::<u64>().ok()? != p.ticks {
                return None;
            }
            let value = |i: usize| data.get(i)?.parse::<u64>().ok();
            Some((
                (p.pid, p.ticks),
                (roots[&at].clone(), value(11)? + value(12)?, value(21)?),
            ))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_warn_for_contention() {
        assert_eq!(
            psi("some avg10=9.00 avg60=4\nfull avg10=12.34 total=10", "full"),
            Some(12.34)
        );
        assert_eq!(levels(100.0, 0.01, [0.0; 3]), HostPressure::default());
        let waiting = [61.0, 10.0, 30.0];
        let calm = levels(20.0, 0.5, waiting);
        assert!(calm.io && !calm.memory && !calm.cpu);
        let busy = levels(99.0, 0.02, waiting);
        assert!(busy.io && busy.memory && busy.cpu);
    }
    #[test]
    #[cfg(target_os = "linux")]
    fn attributes_live_process_to_session() {
        let pid = std::process::id();
        assert!(
            processes(&[("local".into(), pid)])
                .iter()
                .any(|((p, _), (id, _, rss))| *p == pid as i32 && id == "local" && *rss > 0)
        );
    }
}
