//! Format priority is a privacy decision. Select one representation before
//! reading a body; never fall back to an incidental text format on failure.
pub const TEXT: u32 = 13;
pub const DIB: u32 = 8;
pub const DIB_V5: u32 = 17;
const DROP: u32 = 15;

pub struct Formats {
    pub own: u32,
    pub exclude: u32,
    pub ignore: u32,
    pub history: u32,
    pub cloud: u32,
    pub file: [u32; 3],
    pub png: [u32; 2],
}

impl Formats {
    pub fn select(
        &self,
        has: impl Fn(u32) -> bool,
        read_history: impl FnOnce() -> Option<Vec<u8>>,
    ) -> Option<u32> {
        if has(self.own)
            || has(self.exclude)
            || has(self.ignore)
            || has(DROP)
            || self.file.into_iter().any(&has)
        {
            return None;
        }
        if has(self.history) && read_history()?.get(..4)? == [0; 4] {
            return None;
        }
        // CanUploadToCloudClipboard alone does not disable local history.
        [self.png[0], self.png[1], DIB_V5, DIB, TEXT]
            .into_iter()
            .find(|f| has(*f))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const F: Formats = Formats {
        own: 101,
        exclude: 102,
        ignore: 110,
        history: 103,
        cloud: 104,
        file: [105, 106, 107],
        png: [108, 109],
    };

    #[test]
    fn only_one_preferred_format_even_with_incidental_text() {
        let valid = [F.png[0], F.png[1], DIB_V5, DIB, TEXT];
        for (i, format) in valid.iter().enumerate() {
            assert_eq!(
                F.select(|f| valid[i..].contains(&f), || unreachable!()),
                Some(*format)
            );
        }
        for reject in [F.own, F.exclude, F.ignore, DROP].into_iter().chain(F.file) {
            assert!(
                F.select(
                    |f| f == reject || f == F.history || valid.contains(&f),
                    || unreachable!()
                )
                .is_none()
            );
        }
    }

    #[test]
    fn malformed_history_flags_fail_closed_but_cloud_only_is_allowed() {
        let has = |f| [F.history, TEXT].contains(&f);
        for flag in [None, Some(vec![1, 0, 0]), Some(vec![0, 0, 0, 0, 1])] {
            assert!(F.select(has, || flag).is_none())
        }
        assert_eq!(F.select(has, || Some(vec![1, 0, 0, 0])), Some(TEXT));
        assert_eq!(
            F.select(|f| [F.cloud, TEXT].contains(&f), || unreachable!()),
            Some(TEXT)
        );
    }
}
