//! 提權 helper：`--netctl <管道名稱> [zip 路徑]`，沒有視窗，做主程式交代的限制。
//!
//! 協定是一行一個 JSON，一問一答：helper 先回報 `Ready` 或 `Failed`，之後主程式每秒送一次
//! `Sync`（帶目前的限制），helper 回每個程式的流量。主程式不見了（管道斷線）就結束。
//! 能要求的只有「換一組限制」，不能叫 helper 執行別的事。

use std::io::{self, BufRead, Read, Write};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use super::{Program, Rules};

/// 一則訊息的長度上限；超過就當成壞掉的連線。
const MAX_MESSAGE: u64 = 4 * 1024 * 1024;

#[derive(Debug, Serialize, Deserialize, PartialEq)]
pub enum Request {
    /// 套用這組限制（`None` 代表沒變），並回報流量。
    Sync(Option<Rules>),
}

#[derive(Debug, Serialize, Deserialize, PartialEq)]
pub enum Reply {
    Ready,
    Programs(Vec<Program>),
    Failed(String),
}

/// 攔截引擎；測試時換成假的。
pub trait Engine {
    fn set_rules(&mut self, rules: Rules) -> Result<(), String>;
    fn snapshot(&mut self) -> Vec<Program>;
}

pub fn send(writer: &mut impl Write, message: &impl Serialize) -> io::Result<()> {
    let mut line = serde_json::to_vec(message)?;
    line.push(b'\n');
    writer.write_all(&line)?;
    writer.flush()
}

/// 讀一則訊息；對方關掉連線時回傳 None。
pub fn receive<T: DeserializeOwned>(reader: &mut impl BufRead) -> io::Result<Option<T>> {
    let mut line = Vec::new();
    reader
        .by_ref()
        .take(MAX_MESSAGE)
        .read_until(b'\n', &mut line)?;
    if line.is_empty() {
        return Ok(None);
    }
    if line.last() != Some(&b'\n') {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "訊息不完整或太長",
        ));
    }
    Ok(Some(serde_json::from_slice(&line)?))
}

/// 一直服務到主程式離開。
#[cfg_attr(not(windows), allow(dead_code))]
pub fn serve(
    reader: &mut impl BufRead,
    writer: &mut impl Write,
    engine: &mut impl Engine,
) -> io::Result<()> {
    send(writer, &Reply::Ready)?;
    while let Some(Request::Sync(rules)) = receive(reader)? {
        if let Some(rules) = rules
            && let Err(reason) = engine.set_rules(rules)
        {
            // 套用失敗就不能假裝限制還在：回報後結束，網路恢復正常。
            return send(writer, &Reply::Failed(reason));
        }
        send(writer, &Reply::Programs(engine.snapshot()))?;
    }
    Ok(())
}

/// helper 程序的進入點，回傳結束代碼。
#[cfg(windows)]
pub fn run(args: &[String]) -> i32 {
    use super::{driver, engine::DivertEngine, pipe};
    use std::path::Path;

    // 任何一條執行緒 panic 都直接結束：留著攔截中的 handle 卻沒人處理封包，整台電腦會斷網。
    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        hook(info);
        std::process::exit(101);
    }));

    let Some(name) = args.first() else {
        return 2;
    };
    let mut connection = match pipe::connect(name) {
        Ok(connection) => connection,
        Err(_) => return 2,
    };
    let start = || -> Result<DivertEngine, String> {
        if !crate::elevate::is_admin() {
            return Err("需要系統管理員權限。".to_string());
        }
        let dir = driver::install_dir().ok_or("找不到 Program Files 資料夾。")?;
        driver::install(args.get(1).map(Path::new), &dir)?;
        DivertEngine::start(&dir.join(driver::DLL_NAME))
    };
    let mut engine = match start() {
        Ok(engine) => engine,
        Err(reason) => {
            let _ = send(&mut connection.writer, &Reply::Failed(reason));
            return 1;
        }
    };
    let _ = serve(&mut connection.reader, &mut connection.writer, &mut engine);
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::netcontrol::Rule;
    use std::io::BufReader;

    #[derive(Default)]
    struct Fake {
        applied: Vec<Rules>,
        fail: bool,
    }

    impl Engine for Fake {
        fn set_rules(&mut self, rules: Rules) -> Result<(), String> {
            self.applied.push(rules);
            if self.fail {
                Err("驅動不見了".into())
            } else {
                Ok(())
            }
        }

        fn snapshot(&mut self) -> Vec<Program> {
            vec![Program {
                key: "a.exe".into(),
                path: "A.exe".into(),
                down: 1.5,
                ..Program::default()
            }]
        }
    }

    fn rules() -> Rules {
        Rules::from([(
            "a.exe".to_string(),
            Rule {
                path: "A.exe".into(),
                down: Some(1024),
                up: None,
                blocked: false,
            },
        )])
    }

    fn talk(requests: &[Request], engine: &mut Fake) -> Vec<Reply> {
        let mut input = Vec::new();
        for request in requests {
            send(&mut input, request).unwrap();
        }
        let mut output = Vec::new();
        serve(&mut BufReader::new(&input[..]), &mut output, engine).unwrap();
        let mut reader = BufReader::new(&output[..]);
        std::iter::from_fn(|| receive(&mut reader).unwrap()).collect()
    }

    #[test]
    fn applies_rules_and_reports_until_the_app_leaves() {
        let mut engine = Fake::default();
        let replies = talk(
            &[Request::Sync(Some(rules())), Request::Sync(None)],
            &mut engine,
        );
        assert_eq!(engine.applied, [rules()]);
        assert_eq!(replies.len(), 3);
        assert_eq!(replies[0], Reply::Ready);
        assert!(matches!(&replies[2], Reply::Programs(list) if list[0].down == 1.5));
    }

    #[test]
    fn stops_when_the_rules_cannot_be_applied() {
        let mut engine = Fake {
            fail: true,
            ..Fake::default()
        };
        let replies = talk(
            &[Request::Sync(Some(rules())), Request::Sync(None)],
            &mut engine,
        );
        assert_eq!(replies, [Reply::Ready, Reply::Failed("驅動不見了".into())]);
    }

    /// 整條路走一次：管道、安裝驅動檔、載入 DLL、開驅動。要系統管理員權限，
    /// 並先下載官方 zip：`WINDIVERT_ZIP=C:\\…\\WinDivert-2.2.2-A.zip cargo test -- --ignored whole_helper`。
    /// 驅動載不進去的環境（例如 Wine）會印出原因。
    #[cfg(windows)]
    #[test]
    #[ignore]
    fn whole_helper_starts_or_explains() {
        let zip = std::env::var("WINDIVERT_ZIP").expect("要設 WINDIVERT_ZIP");
        let server = super::super::pipe::Server::create().unwrap();
        let args = [server.name.clone(), zip];
        let helper = std::thread::spawn(move || run(&args));
        let mut connection = server
            .accept(std::process::id(), || true)
            .expect("helper 沒有連上");
        let first: Reply = receive(&mut connection.reader).unwrap().unwrap();
        println!("{first:?}");
        if first == Reply::Ready {
            for _ in 0..3 {
                send(&mut connection.writer, &Request::Sync(None)).unwrap();
                println!("{:?}", receive::<Reply>(&mut connection.reader).unwrap());
                std::thread::sleep(std::time::Duration::from_secs(1));
            }
        }
        drop(connection);
        let _ = helper.join();
        let dir = super::super::driver::install_dir().unwrap();
        assert!(super::super::driver::installed_in(&dir));
    }

    #[test]
    fn rejects_garbage_and_cut_off_messages() {
        assert!(receive::<Request>(&mut &b"{oops}\n"[..]).is_err());
        assert!(receive::<Request>(&mut &b"{\"Sync\":null}"[..]).is_err());
        assert_eq!(receive::<Request>(&mut &b""[..]).unwrap(), None);
    }
}
