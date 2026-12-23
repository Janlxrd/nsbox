use std::{ffi::CString, fs, io, os::unix::ffi::OsStrExt, path::Path};

use crate::config::{Controller, JailConfig};

fn c_path(path: &Path) -> io::Result<CString> {
    CString::new(path.as_os_str().as_bytes()).map_err(io::Error::other)
}

fn check(result: libc::c_int) -> io::Result<()> {
    if result == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

pub fn mount_tmpfs(target: &Path, size: u64) -> io::Result<()> {
    let target = c_path(target)?;
    let options = CString::new(format!("size={size}")).map_err(io::Error::other)?;
    check(unsafe {
        libc::mount(
            c"".as_ptr(),
            target.as_ptr(),
            c"tmpfs".as_ptr(),
            0,
            options.as_ptr().cast(),
        )
    })
}

pub fn unmount(target: &Path) -> io::Result<()> {
    let target = c_path(target)?;
    check(unsafe { libc::umount2(target.as_ptr(), libc::MNT_DETACH) })
}

pub fn terminate(pid: u32) -> io::Result<()> {
    check(unsafe { libc::kill(pid as libc::pid_t, libc::SIGTERM) })
}

pub fn init_cgroups(config: &JailConfig) -> io::Result<u8> {
    let version = cgroup_version(config);
    if version == 1 {
        for controller in controllers(config).into_iter().filter(|c| c.in_use) {
            fs::create_dir_all(Path::new(&controller.mount).join(&controller.parent))?;
        }
    } else {
        init_cgroup_v2(Path::new(&config.cgroupv2_mount))?;
    }
    Ok(version)
}

fn controllers(config: &JailConfig) -> [&Controller; 4] {
    [&config.mem, &config.pids, &config.net_cls, &config.cpu]
}

fn cgroup_version(config: &JailConfig) -> u8 {
    let v1_exists = controllers(config)
        .iter()
        .any(|controller| Path::new(&controller.mount).exists());
    let v2_exists = Path::new(&config.cgroupv2_mount)
        .join("cgroup.controllers")
        .exists();
    let configured = if config.use_cgroupv2 { 2 } else { 1 };

    match (v1_exists, v2_exists) {
        (true, true) => configured,
        (true, false) => {
            if configured == 2 {
                log::warn!("use_cgroupv2 is set, but only cgroup v1 was found. NsJail will fail.");
            }
            1
        }
        (false, true) => 2,
        (false, false) => {
            log::warn!("No cgroup controllers were found. Using version {configured}.");
            configured
        }
    }
}

fn init_cgroup_v2(mount: &Path) -> io::Result<()> {
    let subtree_control = mount.join("cgroup.subtree_control");
    if !fs::read_to_string(&subtree_control)?.trim().is_empty() {
        return Ok(());
    }

    let init = mount.join("init");
    fs::create_dir_all(&init)?;
    for pid in fs::read_to_string(mount.join("cgroup.procs"))?.split_whitespace() {
        fs::write(init.join("cgroup.procs"), pid)?;
    }
    for controller in fs::read_to_string(mount.join("cgroup.controllers"))?.split_whitespace() {
        fs::write(&subtree_control, format!("+{controller}"))?;
    }
    Ok(())
}

pub fn should_ignore_swap_limit(config: &JailConfig, cgroup_version: u8) -> io::Result<bool> {
    if config.mem_max <= 0 {
        return Ok(false);
    }
    if config.memsw_max <= 0 && config.swap_max < 0 {
        log::warn!("Memory is limited, but swap is not.");
        return Ok(false);
    }
    let controller_missing = !swap_controller_exists(config, cgroup_version)?;
    if controller_missing && swap_is_enabled()? {
        log::warn!(
            "Swap is on, but its cgroup controller is not, so NsJail can't limit memory properly. \
             Turn swap off or enable the controller."
        );
    }
    Ok(controller_missing)
}

fn swap_controller_exists(config: &JailConfig, cgroup_version: u8) -> io::Result<bool> {
    if cgroup_version == 1 {
        let file = Path::new(&config.mem.mount).join("memory.memsw.max_usage_in_bytes");
        return Ok(file.exists());
    }
    let child =
        Path::new(&config.cgroupv2_mount).join(format!("nsbox-temp-{}", std::process::id()));
    fs::create_dir(&child)?;
    let exists = child.join("memory.swap.max").exists();
    fs::remove_dir(child)?;
    Ok(exists)
}

fn swap_is_enabled() -> io::Result<bool> {
    let meminfo = fs::read_to_string("/proc/meminfo")?;
    let total = meminfo
        .lines()
        .find_map(|line| line.strip_prefix("SwapTotal:"))
        .and_then(|value| value.split_whitespace().next());
    Ok(total.is_some_and(|value| value != "0"))
}
