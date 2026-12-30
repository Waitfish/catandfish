use std::sync::LazyLock;

const REGISTRY: &str = include_str!("../assets/ieee/oui.tsv");

static ASSIGNMENTS: LazyLock<Vec<(&str, &str)>> = LazyLock::new(|| {
    let mut entries: Vec<_> = REGISTRY
        .lines()
        .filter(|line| !line.starts_with('#'))
        .filter_map(|line| line.split_once('\t'))
        .collect();
    entries.sort_unstable_by_key(|&(prefix, _)| prefix);
    entries
});

pub fn vendor(mac: [u8; 6]) -> Option<&'static str> {
    // Locally administered and multicast addresses do not identify a vendor.
    if mac[0] & 0b11 != 0 || mac == [0; 6] {
        return None;
    }
    let mut digits = [0; 10];
    let hex = b"0123456789ABCDEF";
    for (byte, pair) in mac.iter().zip(digits.chunks_exact_mut(2)) {
        pair[0] = hex[(byte >> 4) as usize];
        pair[1] = hex[(byte & 0x0f) as usize];
    }
    let address = std::str::from_utf8(&digits).ok()?;
    [9, 7, 6].into_iter().find_map(|width| {
        let prefix = &address[..width];
        ASSIGNMENTS
            .binary_search_by_key(&prefix, |&(entry, _)| entry)
            .ok()
            .map(|index| ASSIGNMENTS[index].1)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identifies_hikvision_from_the_mac_in_the_reference_scan() {
        assert_eq!(
            vendor([0xe8, 0xa0, 0xed, 0xcc, 0xe9, 0x73]),
            Some("Hangzhou Hikvision Digital Technology Co.,Ltd.")
        );
        assert_eq!(vendor([0xea, 0xa0, 0xed, 0xcc, 0xe9, 0x73]), None);
        assert_eq!(vendor([0; 6]), None);
    }
}
