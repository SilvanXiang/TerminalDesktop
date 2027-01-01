use std::{collections::HashMap, ptr::null_mut};
use windows_sys::Win32::System::Performance::*;

pub(super) struct Counter {
    query: PDH_HQUERY,
    counter: PDH_HCOUNTER,
}

impl Counter {
    pub fn new() -> Option<Self> {
        let mut query = null_mut();
        // Query and counter handles stay on the sampling thread.
        unsafe {
            if PdhOpenQueryW(std::ptr::null(), 0, &mut query) != 0 {
                return None;
            }
            let mut value = Self {
                query,
                counter: null_mut(),
            };
            if PdhAddEnglishCounterW(
                query,
                windows_sys::core::w!("\\GPU Engine(*)\\Utilization Percentage"),
                0,
                &mut value.counter,
            ) != 0
            {
                return None;
            }
            Some(value)
        }
    }
    pub fn sample(&self) -> Option<f64> {
        let (mut len, mut count) = (0, 0);
        // PDH returns an aligned array followed by its UTF-16 names in the same buffer.
        unsafe {
            if PdhCollectQueryData(self.query) != 0
                || PdhGetFormattedCounterArrayW(
                    self.counter,
                    PDH_FMT_DOUBLE,
                    &mut len,
                    &mut count,
                    null_mut(),
                ) != PDH_MORE_DATA
            {
                return None;
            }
            let mut items = vec![
                PDH_FMT_COUNTERVALUE_ITEM_W::default();
                (len as usize).div_ceil(size_of::<PDH_FMT_COUNTERVALUE_ITEM_W>())
            ];
            if PdhGetFormattedCounterArrayW(
                self.counter,
                PDH_FMT_DOUBLE,
                &mut len,
                &mut count,
                items.as_mut_ptr(),
            ) != 0
            {
                return None;
            }
            let end = items.as_ptr().addr() + len as usize;
            let mut totals = HashMap::<String, f64>::new();
            for item in items.get(..count as usize)? {
                if !matches!(
                    item.FmtValue.CStatus,
                    PDH_CSTATUS_VALID_DATA | PDH_CSTATUS_NEW_DATA
                ) {
                    continue;
                }
                let addr = item.szName.addr();
                if addr < items.as_ptr().addr() || addr >= end || !item.szName.is_aligned() {
                    continue;
                }
                let name = std::slice::from_raw_parts(item.szName, (end - addr) / 2);
                let name = String::from_utf16_lossy(&name[..name.iter().position(|&c| c == 0)?]);
                // Sum processes sharing the same physical engine, then show the busiest engine.
                if let Some((_, engine)) = name.split_once("_luid_") {
                    *totals.entry(engine.to_owned()).or_default() +=
                        item.FmtValue.Anonymous.doubleValue;
                }
            }
            totals
                .into_values()
                .reduce(f64::max)
                .map(|n| n.clamp(0., 100.))
        }
    }
}
impl Drop for Counter {
    fn drop(&mut self) {
        unsafe {
            PdhCloseQuery(self.query);
        }
    }
}
