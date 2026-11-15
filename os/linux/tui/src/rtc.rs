//! The phone's PMIC real-time clock (/dev/rtc0, ums9117-pmic). It keeps
//! running while the phone is off (on the main battery) and holds LOCAL
//! time, as stock MOCOR keeps it; the kernel does not set its clock from it
//! (RTC_HCTOSYS is off), so the interface does: at start, read the RTC and
//! apply the time zone; whenever the clock or the time zone is set, write it
//! back. The modem's AT+CCLK reads the same counters.

#[repr(C)]
#[derive(Default)]
struct RtcTime {
    sec: i32,
    min: i32,
    hour: i32,
    mday: i32,
    mon: i32,
    year: i32,
    wday: i32,
    yday: i32,
    isdst: i32,
}

const RTC_RD_TIME: u32 = 0x8024_7009; // _IOR('p', 0x09, struct rtc_time)
const RTC_SET_TIME: u32 = 0x4024_700a; // _IOW('p', 0x0a, struct rtc_time)
const DEV: &str = "/dev/rtc0\0";
/// Anything before this (2023-11) is "the clock was never set".
pub const SANE: i64 = 1_700_000_000;

pub fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

fn ioctl(write: bool, r: &mut RtcTime) -> bool {
    unsafe {
        let fd = libc::open(DEV.as_ptr().cast(), if write { libc::O_WRONLY } else { libc::O_RDONLY });
        if fd < 0 {
            return false;
        }
        let ok = libc::ioctl(fd, (if write { RTC_SET_TIME } else { RTC_RD_TIME }) as _, r as *mut RtcTime) == 0;
        libc::close(fd);
        ok
    }
}

/// System clock from the RTC, if the system clock is not set yet.
/// Call after the time zone is applied. Returns true when it set the clock.
pub fn load() -> bool {
    if now() > SANE {
        return false;
    }
    let mut r = RtcTime::default();
    if !ioctl(false, &mut r) {
        return false;
    }
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    tm.tm_year = r.year;
    tm.tm_mon = r.mon;
    tm.tm_mday = r.mday;
    tm.tm_hour = r.hour;
    tm.tm_min = r.min;
    tm.tm_sec = r.sec;
    tm.tm_isdst = -1;
    let t = unsafe { libc::mktime(&mut tm) } as i64;
    t > SANE && set_clock(t, false)
}

/// The current system time, as local time, into the RTC.
pub fn save() -> bool {
    let t = now();
    if t <= SANE {
        return false;
    }
    let tt: libc::time_t = t as _;
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    if unsafe { libc::localtime_r(&tt, &mut tm) }.is_null() {
        return false;
    }
    let mut r = RtcTime { sec: tm.tm_sec, min: tm.tm_min, hour: tm.tm_hour, mday: tm.tm_mday, mon: tm.tm_mon, year: tm.tm_year, ..Default::default() };
    ioctl(true, &mut r)
}

/// Set the system clock (seconds since 1970, UTC); with `keep` also the RTC.
pub fn set_clock(t: i64, keep: bool) -> bool {
    let ts = libc::timespec { tv_sec: t as _, tv_nsec: 0 };
    if unsafe { libc::clock_settime(libc::CLOCK_REALTIME, &ts) } != 0 {
        return false;
    }
    if keep {
        save();
    }
    true
}
