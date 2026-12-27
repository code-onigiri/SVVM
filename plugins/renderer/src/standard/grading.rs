use super::*;
use std::{fs::File, io::{BufRead, BufReader, Read}, path::Path};

pub fn cube_path(name: &str) -> Result<std::path::PathBuf, String> {
    let path = Path::new(name).canonicalize().map_err(|e| format!("{name}: {e}"))?;
    if !path.is_file() || !path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("cube")) {
        return Err(format!("{name}: expected a local .cube file"));
    }
    // lut3d also accepts 1D-only cubes. Require a 3D table, leaving the sample parser to FFmpeg.
    let file = File::open(&path).map_err(|e| format!("{name}: {e}"))?;
    let mut header = BufReader::new(file.take(64 * 1024));
    let mut line = String::new();
    while header.read_line(&mut line).map_err(|e| format!("{name}: {e}"))? != 0 {
        let mut words = line.split_ascii_whitespace();
        if words.next() == Some("LUT_3D_SIZE") {
            if matches!(words.next().and_then(|s| s.parse::<u16>().ok()), Some(2..=256)) {
                return Ok(path);
            }
            break;
        }
        line.clear();
    }
    Err(format!("{name}: missing or invalid LUT_3D_SIZE (expected 2–256)"))
}

pub(super) fn render(out: &mut String, v: &Video<'_>) -> bool {
    if v.text().is_empty() || (!v.animated(0) && v.n(0) == 0.) {
        return false;
    }
    let path = match cube_path(v.text()) {
        Ok(path) => crate::export::escape_filter_path(&path),
        Err(error) => {
            v.fail(error);
            return false;
        }
    };
    let interp = ["nearest", "trilinear", "tetrahedral"][v.n(1) as usize];
    let mix = v.animated(0) || v.n(0) != 100.;
    let id = v.seed;
    out.push_str("format=gbrap,");
    if mix {
        write!(out, "split[lutBase{id}][lutIn{id}];[lutIn{id}]").unwrap();
    }
    write!(out, "lut3d=file='{path}':interp={interp}").unwrap();
    if mix {
        write!(out, "[lutOut{id}];[lutBase{id}][lutOut{id}]blend=all_expr='A+(B-A)*({})/100'", v.p(0)).unwrap();
    }
    out.push(',');
    false
}
