//! Output of `nettop -P -x -L 1 -J bytes_in,bytes_out` (macOS). Kept apart from the macOS probe
//! so it is tested everywhere.

use std::collections::HashMap;

/// Cumulative bytes (in plus out) per pid. Rows look like `name.pid,in,out,`; the name may
/// itself hold dots, spaces and commas, so the row is read from the right.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn parse_nettop(text: &str) -> HashMap<u32, u64> {
    let mut out = HashMap::new();
    for line in text.lines() {
        let line = line.trim_end_matches(['\r', ',']);
        let mut parts = line.rsplitn(3, ',');
        let (Some(bytes_out), Some(bytes_in), Some(who)) =
            (parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        let Some((_, pid)) = who.rsplit_once('.') else {
            continue;
        };
        let (Ok(pid), Ok(bytes_in), Ok(bytes_out)) = (
            pid.parse::<u32>(),
            bytes_in.parse::<u64>(),
            bytes_out.parse::<u64>(),
        ) else {
            continue;
        };
        *out.entry(pid).or_insert(0) += bytes_in.saturating_add(bytes_out);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_rows_whose_names_hold_dots_spaces_and_commas() {
        let text = ",bytes_in,bytes_out,\n\
                    syslogd.579,0,60476,\n\
                    Code Helper.1361,1718,2532,\n\
                    com.apple.Safari.Web.4242,10,20,\n\
                    odd, name.77,5,6,\n";
        let m = parse_nettop(text);
        assert_eq!(m[&579], 60476);
        assert_eq!(m[&1361], 4250);
        assert_eq!(m[&4242], 30);
        assert_eq!(m[&77], 11);
        assert_eq!(m.len(), 4);
    }

    #[test]
    fn ignores_the_header_blank_and_damaged_rows() {
        let m = parse_nettop(",bytes_in,bytes_out,\n\nnopid,1,2,\nname.12,x,2,\nname.13,1,\n");
        assert!(m.is_empty());
    }
}
