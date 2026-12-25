/*!
設定ファイルの読み込みと保存

**このツールがファイルを書くのはここだけ。** 書きかけで止まっても設定が
失われないよう、隣に書いてから入れ替える。直前の内容は `.bak` に残す。
*/

use std::io;
use std::path::{Path, PathBuf};

use extrun::config;
use extrun::text::decode_utf8;

const BOM: &[u8] = b"\xEF\xBB\xBF";

/// 開いた設定ファイル
pub struct Store {
    pub path: PathBuf,
    /// 読んだとき（最後に保存したとき）の中身。ファイルが無ければ `None`
    bytes: Option<Vec<u8>>,
}

impl Store {
    /// `extrun.exe` と同じフォルダの設定ファイルを開く
    ///
    /// `extrun-make.exe` は `extrun.exe` の隣に置かれる前提なので、
    /// 探す場所も同じ（カレントディレクトリではない）。
    pub fn open_default() -> Result<(Store, String), String> {
        let path = std::env::current_exe()
            .map_err(|error| error.to_string())?
            .with_file_name(config::CONFIG_FILE_NAME);
        Store::open(path)
    }

    pub fn open(path: PathBuf) -> Result<(Store, String), String> {
        // リンクなら実体の方を扱う。リンクのまま入れ替えると、ただのファイルに
        // 置き換わって実体が更新されなくなる
        let path = match std::fs::symlink_metadata(&path) {
            Ok(meta) if meta.is_symlink() => real_path(&path).unwrap_or(path),
            _ => path,
        };
        let bytes = read(&path).map_err(|error| format!("読み込めませんでした: {}", error))?;
        let text = match &bytes {
            Some(bytes) => decode_utf8(bytes)
                .ok_or("文字コードが UTF-8 ではありません。UTF-8 で保存し直してください。")?,
            None => String::new(),
        };
        Ok((Store { path, bytes }, text))
    }

    pub fn exists(&self) -> bool {
        self.bytes.is_some()
    }

    /// 開いたあとに、ほかのアプリで書き換えられているか
    pub fn changed_outside(&self) -> io::Result<bool> {
        Ok(read(&self.path)? != self.bytes)
    }

    pub fn save(&mut self, text: &str) -> io::Result<()> {
        let mut bytes = Vec::new();
        // BOM は付いていたときだけ付ける
        if self.bytes.as_ref().is_some_and(|old| old.starts_with(BOM)) {
            bytes.extend_from_slice(BOM);
        }
        bytes.extend_from_slice(text.as_bytes());

        // 控えに残すのは**今ファイルにある中身**。ほかで書き換えられたものを
        // 上書きすると決めたときに、それも取り戻せる
        if let Some(current) = read(&self.path)? {
            std::fs::write(beside(&self.path, ".bak"), current)?;
        }
        let temporary = beside(&self.path, ".tmp");
        std::fs::write(&temporary, &bytes)?;
        if let Err(error) = std::fs::rename(&temporary, &self.path) {
            let _ = std::fs::remove_file(&temporary);
            return Err(error);
        }
        self.bytes = Some(bytes);
        Ok(())
    }
}

fn real_path(path: &Path) -> Option<PathBuf> {
    let real = std::fs::canonicalize(path).ok()?;
    // `\\?\C:\...` の形は、開いて渡す先のアプリが受け付けないことがある
    let text = real.to_str()?;
    Some(match text.strip_prefix(r"\\?\") {
        Some(plain) if !plain.starts_with("UNC") => PathBuf::from(plain),
        _ => real,
    })
}

fn read(path: &Path) -> io::Result<Option<Vec<u8>>> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

fn beside(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn 置き場(名前: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("extrun-make-{}-{}", 名前, std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn 保存すると直前の内容が控えに残る() {
        let dir = 置き場("save");
        let path = dir.join("extrun-config.txt");
        std::fs::write(&path, b"\xEF\xBB\xBF[.a]\r\n").unwrap();

        let (mut store, text) = Store::open(path.clone()).unwrap();
        assert_eq!(text, "[.a]\r\n");
        store.save("[.b]\r\n").unwrap();
        // 付いていた BOM は残す
        assert_eq!(std::fs::read(&path).unwrap(), b"\xEF\xBB\xBF[.b]\r\n");
        assert_eq!(
            std::fs::read(dir.join("extrun-config.txt.bak")).unwrap(),
            b"\xEF\xBB\xBF[.a]\r\n"
        );
        assert!(!dir.join("extrun-config.txt.tmp").exists());
        assert!(!store.changed_outside().unwrap());

        std::fs::write(&path, "[.c]").unwrap();
        assert!(store.changed_outside().unwrap());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn ファイルが無ければ空から始めて作れる() {
        let dir = 置き場("new");
        let path = dir.join("extrun-config.txt");
        let (mut store, text) = Store::open(path.clone()).unwrap();
        assert!(!store.exists() && text.is_empty());
        store.save("[.b]\r\n").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"[.b]\r\n");
        assert!(!dir.join("extrun-config.txt.bak").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn utf8_でなければ開かない() {
        let dir = 置き場("sjis");
        let path = dir.join("extrun-config.txt");
        std::fs::write(&path, [0x82, 0xA0]).unwrap();
        assert!(Store::open(path).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
