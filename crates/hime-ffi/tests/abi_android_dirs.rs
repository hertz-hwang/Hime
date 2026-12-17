//! Integration test for the cross-platform data/bundled directory overrides
//! and on-demand pinyin index builder used by the Android shell.

use std::ffi::{CStr, CString};
use std::fs;
use std::path::PathBuf;

use hime_ffi::{
    hime_ensure_data_dir, hime_ensure_pinyin_index, hime_free_string, hime_schemes_dir,
    hime_select_scheme, hime_set_bundled_dir, hime_set_data_dir,
};

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("hime-ffi-android-{}-{tag}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("temp dir created");
    dir
}

#[test]
fn data_dir_bundled_dir_and_ensure_pinyin_index_roundtrip() {
    let root = temp_dir("dirs");
    let data_dir = root.join("user_data");
    let bundled_dir = root.join("bundled");

    // Create a minimal bundled tree with a pinyin scheme and a custom user
    // shuangpin scheme that relies on bundled_dir fallback to find pinyin.
    let bundled_pinyin = bundled_dir.join("schemes/pinyin");
    fs::create_dir_all(&bundled_pinyin).unwrap();
    fs::write(
        bundled_pinyin.join("metadata.toml"),
        "name = \"全拼\"\ndescribe = \"test\"\nauthor = \"test\"\ntype = 0\nmax_code = 32\n",
    )
    .unwrap();
    let py_table = bundled_pinyin.join("py.txt");
    fs::write(&py_table, "你好\tnihao\t500\n开发\tkaifa\t300\n").unwrap();

    let data_c = CString::new(data_dir.to_string_lossy().as_ref()).unwrap();
    let bundled_c = CString::new(bundled_dir.to_string_lossy().as_ref()).unwrap();
    let table_c = CString::new(py_table.to_string_lossy().as_ref()).unwrap();

    unsafe {
        assert!(hime_set_data_dir(data_c.as_ptr()));
        assert!(hime_set_bundled_dir(bundled_c.as_ptr()));
        assert!(hime_ensure_data_dir());

        let schemes_ptr = hime_schemes_dir();
        assert!(!schemes_ptr.is_null());
        let resolved = CStr::from_ptr(schemes_ptr).to_str().unwrap().to_owned();
        hime_free_string(schemes_ptr);
        assert_eq!(PathBuf::from(resolved), data_dir.join("schemes"));

        // Ensure pinyin index builds atomically beside py.txt.
        assert!(hime_ensure_pinyin_index(table_c.as_ptr()));
        assert!(py_table.with_extension("hidx").is_file());
        // Second call is an idempotent no-op returning true.
        assert!(hime_ensure_pinyin_index(table_c.as_ptr()));

        // A user-installed scheme in data_dir/schemes still finds bundled pinyin.
        let user_sp = data_dir.join("schemes/custom_sp");
        fs::create_dir_all(&user_sp).unwrap();
        fs::write(
            user_sp.join("metadata.toml"),
            "name = \"测试双拼\"\ndescribe = \"test\"\nauthor = \"test\"\ntype = 1\n",
        )
        .unwrap();
        let repo_flypy = PathBuf::from(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../data/schemes/flypy/shuangpin.toml"
        ));
        fs::copy(&repo_flypy, user_sp.join("shuangpin.toml")).unwrap();

        let sp_c = CString::new(user_sp.to_string_lossy().as_ref()).unwrap();
        assert!(hime_select_scheme(sp_c.as_ptr()));

        // Clear overrides so nothing leaks.
        assert!(hime_set_data_dir(std::ptr::null()));
        assert!(hime_set_bundled_dir(std::ptr::null()));
    }

    let _ = fs::remove_dir_all(root);
}
