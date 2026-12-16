//! 两个 [`Files`]（给的一方、取的一方）经真的 QUIC 连接说话：消息直接交给对方的 [`Files::handle`]，文件流走连接
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use airhand_proto::files::{FileEntry, FileError, FileKind, FileMsg, WINDOW};
use tokio::sync::mpsc;

use super::*;
use crate::lanes::Router;
use crate::tasks::OwnedTask;

struct ChanPeer(mpsc::UnboundedSender<FileMsg>);

impl Peer for ChanPeer {
    fn send(&self, msg: FileMsg) -> bool {
        self.0.send(msg).is_ok()
    }
}

/// 一对接好的 [`Files`]：`giver` 给、`taker` 取（反过来也行）。`limit`：中转的上限（这里没有直连，都算中转）
struct Pair {
    giver: Files,
    taker: Files,
    /// 取的一方收到的公告
    offers: mpsc::UnboundedReceiver<RemoteOffer>,
    /// 给的一方的文件消息（测试里偷看）
    _tasks: Vec<OwnedTask<()>>,
    _conns: (quinn::Connection, quinn::Connection),
}

async fn pair(limit: Option<u64>) -> Pair {
    const SID: u64 = 42;
    let (a, b) = crate::tests::quic_pair().await;
    let (ra, ta) = Router::start(&a);
    let (rb, tb) = Router::start(&b);
    let (inbox_a, reg_a) = ra.register(SID);
    let (inbox_b, reg_b) = rb.register(SID);
    let (keys_a, keys_b) = crate::secure::FileKeys::test_pair();
    let (to_b, mut from_a) = mpsc::unbounded_channel();
    let (to_a, mut from_b) = mpsc::unbounded_channel();
    let (giver, ga) = Files::start(
        SID,
        Paths::new(a.clone()),
        keys_a,
        limit,
        ChanPeer(to_b),
        inbox_a.files,
    );
    let (taker, gb) = Files::start(
        SID,
        Paths::new(b.clone()),
        keys_b,
        limit,
        ChanPeer(to_a),
        inbox_b.files,
    );
    let (offers_tx, offers) = mpsc::unbounded_channel();
    let t = taker.clone();
    let pump_b = tokio::spawn(async move {
        while let Some(m) = from_a.recv().await {
            if let Some(o) = t.handle(m) {
                let _ = offers_tx.send(o);
            }
        }
    });
    let g = giver.clone();
    let pump_a = tokio::spawn(async move {
        while let Some(m) = from_b.recv().await {
            g.handle(m);
        }
    });
    let keep = tokio::spawn(async move {
        let _keep = (reg_a, reg_b, ta, tb);
        std::future::pending::<()>().await
    });
    Pair {
        giver,
        taker,
        offers,
        _tasks: vec![
            ga,
            gb,
            OwnedTask(pump_a),
            OwnedTask(pump_b),
            OwnedTask(keep),
        ],
        _conns: (a, b),
    }
}

/// 临时目录（测试结束时删掉）
struct Temp(PathBuf);

impl Temp {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "airhand-files-e2e-{name}-{}-{}",
            std::process::id(),
            rand::random::<u32>()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn p(s: &[&str]) -> Vec<String> {
    s.iter().map(|s| s.to_string()).collect()
}

/// 有点规律、又不是全一样的内容（错位了看得出来）
fn content(len: usize, seed: u8) -> Vec<u8> {
    (0..len)
        .map(|i| (i as u32).wrapping_mul(2_654_435_761).to_le_bytes()[1] ^ seed)
        .collect()
}

async fn read_all(f: &mut RemoteFile) -> Result<Vec<u8>, FileError> {
    let mut out = Vec::new();
    let mut buf = vec![0u8; 100_000];
    loop {
        let n = tokio::time::timeout(Duration::from_secs(10), f.read(&mut buf))
            .await
            .expect("reading timed out")?;
        if n == 0 {
            return Ok(out);
        }
        out.extend_from_slice(&buf[..n]);
    }
}

async fn next_offer(pair: &mut Pair) -> RemoteOffer {
    tokio::time::timeout(Duration::from_secs(5), pair.offers.recv())
        .await
        .expect("no offer")
        .unwrap()
}

#[tokio::test]
async fn view_only_revokes_offers_and_resume_requires_a_new_copy() {
    let mut pair = pair(None).await;
    let data = bytes::Bytes::from_static(b"clipboard");
    let first = pair.giver.offer_image(data.clone()).unwrap();
    let old = next_offer(&mut pair).await;
    pair.giver.set_paused(true);
    pair.taker.set_paused(true);
    assert!(!pair.giver.awaiting_ready());
    assert!(pair.giver.offer_image(data.clone()).is_none());
    assert!(!old.is_current());
    assert!(read_all(&mut old.image().unwrap()).await.is_err());
    pair.giver.set_paused(false);
    pair.taker.set_paused(false);
    assert!(read_all(&mut old.image().unwrap()).await.is_err());
    let second = pair.giver.offer_image(data.clone()).unwrap();
    assert!(second > first);
    let new = next_offer(&mut pair).await;
    assert_eq!(read_all(&mut new.image().unwrap()).await.unwrap(), data);
}

/// 图片内容走文件流（可以比大块帧还大）；同名的普通 PNG 文件没有图片标记，不会被自动取回。
#[tokio::test]
async fn clipboard_bitmap_and_copied_png_file_are_distinct() {
    let mut pair = pair(None).await;
    let data = bytes::Bytes::from(content(airhand_proto::MAX_BULK_MSG + 123, 7));
    let clip = pair.giver.offer_image(data.clone()).unwrap();
    let offer = next_offer(&mut pair).await;
    assert_eq!(offer.clip(), clip);
    let item = &offer.items()[0];
    assert_eq!(item.name(), "clipboard.png");
    assert_eq!(item.size, data.len() as u64);
    // 旧端用 open 粘贴文件，新桌面端用 image 取回位图：两者看到同一份字节。
    assert_eq!(
        read_all(&mut offer.open(item.path.clone(), item.size, item.mtime))
            .await
            .unwrap(),
        data
    );
    assert_eq!(read_all(&mut offer.image().unwrap()).await.unwrap(), data);
    offer.ready();
    assert!(pair.giver.await_ready(Duration::from_secs(5)).await);

    let t = Temp::new("plain-png");
    let path = t.0.join("clipboard.png");
    std::fs::write(&path, &data).unwrap();
    pair.giver.offer(Arc::new(LocalFs::new(&[path])));
    assert!(next_offer(&mut pair).await.image().is_none());
    assert!(!offer.is_current());
}

#[tokio::test]
async fn only_bounded_single_file_image_offers_can_be_fetched_as_images() {
    let mut pair = pair(Some(1)).await;
    assert!(pair.giver.offer_image(bytes::Bytes::new()).is_none());
    pair.giver.offer_image(bytes::Bytes::from_static(b"png"));
    let offer = next_offer(&mut pair).await;
    // 位图也遵守中转限额。
    assert_eq!(
        read_all(&mut offer.image().unwrap()).await,
        Err(FileError::TooLarge)
    );
    let entry = offer.items()[0].clone();
    for items in [
        vec![],
        vec![entry.clone(), entry.clone()],
        vec![FileEntry {
            size: 0,
            ..entry.clone()
        }],
        vec![FileEntry {
            size: airhand_proto::files::MAX_CLIPBOARD_PNG as u64 + 1,
            ..entry.clone()
        }],
        vec![FileEntry {
            kind: FileKind::Dir,
            ..entry
        }],
    ] {
        let offer = pair
            .taker
            .handle(FileMsg::Offer {
                clip: 2,
                items,
                png: true,
                job_id: None,
            })
            .unwrap();
        assert!(offer.image().is_none());
    }
}

/// 复制一个文件夹：取的一方列出整棵树、一个个读出来，和原来的一样；大文件（好几个额度窗口）也一样；
/// 跳着读也对；对方放好了（Ready）给的一方就不再等
#[tokio::test]
async fn a_folder_travels_on_paste() {
    let t = Temp::new("folder");
    let dir = t.0.join("photos");
    std::fs::create_dir_all(dir.join("2024").join("empty")).unwrap();
    let big = content(3 * WINDOW as usize + 12_345, 1);
    std::fs::write(dir.join("big.bin"), &big).unwrap();
    std::fs::write(dir.join("2024").join("a.txt"), b"hello").unwrap();
    std::fs::write(dir.join("2024").join("zero"), b"").unwrap();
    std::fs::write(t.0.join("note.txt"), content(1000, 2)).unwrap();
    let mut pair = pair(None).await;

    let provider = Arc::new(LocalFs::new(&[dir.clone(), t.0.join("note.txt")]));
    let clip = pair.giver.offer(provider).unwrap();
    assert!(pair.giver.awaiting_ready());
    let offer = next_offer(&mut pair).await;
    assert_eq!(offer.clip(), clip);
    assert!(offer.is_current());
    let names: Vec<_> = offer.items().iter().map(|i| (i.name(), i.kind)).collect();
    assert_eq!(
        names,
        [("photos", FileKind::Dir), ("note.txt", FileKind::File)]
    );
    offer.ready();
    assert!(pair.giver.await_ready(Duration::from_secs(5)).await);
    assert!(!pair.giver.awaiting_ready());

    let tree = offer.list(&p(&["photos"]), true).await.unwrap();
    let paths: Vec<_> = tree.iter().map(|e| (e.path.join("/"), e.kind)).collect();
    assert_eq!(
        paths,
        [
            ("2024".to_string(), FileKind::Dir),
            ("big.bin".to_string(), FileKind::File),
            ("2024/a.txt".to_string(), FileKind::File),
            ("2024/empty".to_string(), FileKind::Dir),
            ("2024/zero".to_string(), FileKind::File),
        ]
    );
    let one = offer.list(&p(&["photos", "2024"]), false).await.unwrap();
    assert_eq!(one.len(), 3);

    for e in tree.iter().filter(|e| e.kind == FileKind::File) {
        let mut path = p(&["photos"]);
        path.extend(e.path.iter().cloned());
        let mut f = offer.open(path.clone(), e.size, e.mtime);
        let got = read_all(&mut f).await.unwrap();
        let want = std::fs::read(dir.join(e.path.join("/"))).unwrap();
        assert_eq!(got.len(), want.len(), "{path:?}");
        assert!(got == want, "{path:?}");
    }
    // 跳着读：从中间开始，再跳回前面
    let size = big.len() as u64;
    let mut f = offer.open(p(&["photos", "big.bin"]), size, None);
    f.seek(size - 10);
    let mut buf = [0u8; 64];
    let n = f.read(&mut buf).await.unwrap();
    assert_eq!(&buf[..n], &big[big.len() - 10..]);
    assert_eq!(f.read(&mut buf).await.unwrap(), 0);
    f.seek(5);
    let n = f.read(&mut buf).await.unwrap();
    assert!(n > 0);
    assert_eq!(&buf[..n], &big[5..5 + n]);
    drop(f);
    // 最上层的文件
    let note = &offer.items()[1];
    let mut f = offer.open(note.path.clone(), note.size, note.mtime);
    assert_eq!(read_all(&mut f).await.unwrap(), content(1000, 2));
}

/// 没有直连时一次粘贴（一个公告）经中转的总量不能超过上限：超过了给的一方回答太大，取的一方读不了，
/// 两边都告诉用户；没超过的照样传
#[tokio::test]
async fn too_much_for_the_relay_is_refused() {
    let t = Temp::new("limit");
    let dir = t.0.join("d");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("a"), content(600, 3)).unwrap();
    std::fs::write(dir.join("b"), content(600, 4)).unwrap();
    std::fs::write(t.0.join("small"), content(600, 5)).unwrap();
    let mut pair = pair(Some(1000)).await;
    let mut giver_notices = pair.giver.notices();
    let mut taker_notices = pair.taker.notices();

    // 文件夹一共 1200 字节：哪个文件都取不了（虽然每个都不到上限）
    pair.giver
        .offer(Arc::new(LocalFs::new(std::slice::from_ref(&dir))));
    let offer = next_offer(&mut pair).await;
    let tree = offer.list(&p(&["d"]), true).await.unwrap();
    let a = &tree[0];
    let mut f = offer.open(p(&["d", "a"]), a.size, a.mtime);
    assert_eq!(read_all(&mut f).await, Err(FileError::TooLarge));
    let n = giver_notices.recv().await.unwrap();
    assert_eq!((n.name.as_str(), n.error), ("a", FileError::TooLarge));
    let n = taker_notices.recv().await.unwrap();
    assert_eq!((n.name.as_str(), n.error), ("a", FileError::TooLarge));

    // 只有 600 字节的：照样传
    pair.giver
        .offer(Arc::new(LocalFs::new(&[t.0.join("small")])));
    let offer = next_offer(&mut pair).await;
    let small = &offer.items()[0];
    let mut f = offer.open(small.path.clone(), small.size, small.mtime);
    assert_eq!(read_all(&mut f).await.unwrap(), content(600, 5));
}

/// 复制之后文件变了：给的一方不给（大小对不上）；公告外面的、过期的公告、取用编号不递增的都不给
#[tokio::test]
async fn changed_missing_and_replayed_requests_fail() {
    let t = Temp::new("changed");
    std::fs::write(t.0.join("f"), content(100, 6)).unwrap();
    std::fs::write(t.0.join("g"), content(100, 7)).unwrap();
    let mut pair = pair(None).await;
    pair.giver.offer(Arc::new(LocalFs::new(&[t.0.join("f")])));
    let offer = next_offer(&mut pair).await;
    let item = offer.items()[0].clone();
    std::fs::write(t.0.join("f"), content(150, 6)).unwrap();
    let mut f = offer.open(item.path.clone(), item.size, item.mtime);
    assert_eq!(read_all(&mut f).await, Err(FileError::Changed));
    let mut f = offer.open(p(&["g"]), 100, None);
    assert_eq!(read_all(&mut f).await, Err(FileError::NotFound));
    let mut f = offer.open(p(&["f", "..", "g"]), 100, None);
    assert_eq!(read_all(&mut f).await, Err(FileError::Invalid));

    // 之后又公告了两次：最早的那个过期了
    pair.giver.offer(Arc::new(LocalFs::new(&[t.0.join("g")])));
    let second = next_offer(&mut pair).await;
    assert!(!offer.is_current() && second.is_current());
    pair.giver.offer(Arc::new(LocalFs::new(&[t.0.join("g")])));
    let _third = next_offer(&mut pair).await;
    let mut f = offer.open(p(&["f"]), 150, None);
    assert_eq!(read_all(&mut f).await, Err(FileError::Expired));
    // 还留着上一个：正在从它复制的照样复制得完
    let mut f = second.open(p(&["g"]), 100, None);
    assert_eq!(read_all(&mut f).await.unwrap(), content(100, 7));
    // 对方的剪贴板换成了文字
    pair.taker.remote_cleared();
    assert!(!_third.is_current());

    // 编号不递增的取用（同一把密钥不能加密两份内容）
    let (tx, mut rx) = mpsc::unbounded_channel();
    let spy = Files::start(
        1,
        Paths::new(pair._conns.0.clone()),
        crate::secure::FileKeys::test_pair().0,
        None,
        ChanPeer(tx),
        mpsc::unbounded_channel().1,
    )
    .0;
    let clip = spy.offer(Arc::new(LocalFs::new(&[t.0.join("g")]))).unwrap();
    let _ = rx.recv().await;
    let fetch = |fetch| FileMsg::Fetch {
        fetch,
        clip,
        path: p(&["g"]),
        offset: 0,
        size: 100,
        mtime: None,
        until: WINDOW,
    };
    spy.handle(fetch(5));
    spy.handle(FileMsg::Cancel { fetch: 5 });
    spy.handle(fetch(5));
    let failed = loop {
        match tokio::time::timeout(Duration::from_secs(5), rx.recv())
            .await
            .unwrap()
        {
            Some(FileMsg::Failed { fetch: 5, error }) => break error,
            Some(_) => continue,
            None => panic!(),
        }
    };
    assert_eq!(failed, FileError::Invalid);
}

/// 读到一半不要了（本机程序取消了粘贴）：给的一方停下，不再占着名额；会话结束了读的都是 Closed
#[tokio::test]
async fn cancelling_stops_the_giver() {
    let t = Temp::new("cancel");
    std::fs::write(t.0.join("big"), content(4 * WINDOW as usize, 8)).unwrap();
    let mut pair = pair(None).await;
    pair.giver.offer(Arc::new(LocalFs::new(&[t.0.join("big")])));
    let offer = next_offer(&mut pair).await;
    let item: FileEntry = offer.items()[0].clone();
    for _ in 0..(MAX_SERVING + 2) {
        let mut f = offer.open(item.path.clone(), item.size, item.mtime);
        let mut buf = [0u8; 1000];
        assert_eq!(f.read(&mut buf).await.unwrap(), 1000);
        drop(f);
    }
    // 取消了的都不再占着名额：再取一个照样取得到
    let mut f = offer.open(item.path.clone(), item.size, item.mtime);
    assert_eq!(read_all(&mut f).await.unwrap().len(), item.size as usize);
    let serving = || serve::serving(&pair.giver.0);
    for _ in 0..100 {
        if serving() == 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(serving(), 0);

    let mut f = offer.open(item.path.clone(), item.size, item.mtime);
    pair.taker.close();
    assert_eq!(read_all(&mut f).await, Err(FileError::Closed));
}

/// 平台的回调线程上用阻塞的读法（会话的运行时在测试的线程上照常跑）
#[tokio::test]
async fn blocking_reads_from_a_platform_thread() {
    let t = Temp::new("blocking");
    let data = content(WINDOW as usize + 77, 9);
    std::fs::write(t.0.join("x"), &data).unwrap();
    let mut pair = pair(None).await;
    pair.giver.offer(Arc::new(LocalFs::new(&[t.0.join("x")])));
    let offer = next_offer(&mut pair).await;
    let (done, got) = tokio::sync::oneshot::channel();
    std::thread::spawn(move || {
        let tree = offer.list_blocking(&p(&["x"]), false);
        // 文件不能列
        assert_eq!(tree.err(), Some(FileError::NotFound));
        let item = offer.items()[0].clone();
        let mut f = offer.open(item.path, item.size, item.mtime);
        let mut out = Vec::new();
        let mut buf = vec![0u8; 4096];
        loop {
            let n = f.read_blocking(&mut buf).unwrap();
            if n == 0 {
                break;
            }
            out.extend_from_slice(&buf[..n]);
        }
        let _ = done.send(out);
    });
    let got = tokio::time::timeout(Duration::from_secs(20), got)
        .await
        .unwrap()
        .unwrap();
    assert!(got == data);
}

/// 独立文件管理器公告（`offer_managed`）与剪贴板公告（`offer`）互不覆盖、互不干扰，也不污染剪贴板。
#[tokio::test]
async fn manager_offers_and_clipboard_offers_do_not_evict_each_other() {
    let t = Temp::new("isolated-offers");
    let clip_path = t.0.join("clip.txt");
    let mgr_path = t.0.join("mgr.bin");
    std::fs::write(&clip_path, b"clipboard-data").unwrap();
    let mgr_data = content(128 * 1024, 11);
    std::fs::write(&mgr_path, &mgr_data).unwrap();

    let mut pair = pair(None).await;
    let mut managed_rx = pair.taker.managed_offers();
    let mut giver_progress = pair.giver.progress();
    let mut taker_progress = pair.taker.progress();

    // 1. 先发一个剪贴板公告
    let clip_id = pair
        .giver
        .offer(Arc::new(LocalFs::new(std::slice::from_ref(&clip_path))))
        .unwrap();
    let clip_offer = next_offer(&mut pair).await;
    assert_eq!(clip_offer.clip(), clip_id);
    assert!(!clip_offer.is_managed());

    // 2. 连发 8 次独立文件管理器公告：绝对不能把剪贴板公告挤掉，也不应触发对端剪贴板 `offers` 通道
    let mut mgr_clips = Vec::new();
    for job_id in 100..108 {
        let c = pair
            .giver
            .offer_managed(Arc::new(LocalFs::new(std::slice::from_ref(&mgr_path))), job_id)
            .unwrap();
        mgr_clips.push((job_id, c));
        let received = tokio::time::timeout(Duration::from_secs(5), managed_rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(received.clip(), c);
        assert_eq!(received.job_id(), Some(job_id));
        assert!(received.is_managed());
        assert!(!received.is_current());
        assert!(pair.taker.managed_offer(c).is_some());
    }
    assert!(
        tokio::time::timeout(Duration::from_millis(50), pair.offers.recv())
            .await
            .is_err(),
        "managed offers must never enter clipboard offers channel"
    );

    // 3. 之前的剪贴板公告仍然有效、未过期
    assert!(clip_offer.is_current());
    let clip_item = &clip_offer.items()[0];
    assert_eq!(
        read_all(&mut clip_offer.open(clip_item.path.clone(), clip_item.size, clip_item.mtime))
            .await
            .unwrap(),
        b"clipboard-data"
    );

    // 4. 取回第一个受管公告，验证内容完整且双方均上报 Completed 进度事件
    let (first_job, first_mgr_clip) = mgr_clips[0];
    let mgr_offer = pair.taker.managed_offer(first_mgr_clip).unwrap();
    let mgr_item = &mgr_offer.items()[0];
    let got = read_all(&mut mgr_offer.open(mgr_item.path.clone(), mgr_item.size, mgr_item.mtime))
        .await
        .unwrap();
    assert_eq!(got, mgr_data);

    async fn wait_completed(
        rx: &mut tokio::sync::broadcast::Receiver<TransferProgressEvent>,
        dir: TransferDirection,
        job: u64,
    ) -> TransferProgressEvent {
        tokio::time::timeout(Duration::from_secs(5), async move {
            loop {
                match rx.recv().await {
                    Ok(ev)
                        if ev.direction == dir
                            && ev.job_id == Some(job)
                            && ev.state == FsTransferState::Completed =>
                    {
                        return ev;
                    }
                    Ok(_) => continue,
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(e) => panic!("progress channel closed: {e}"),
                }
            }
        })
        .await
        .expect("expected Completed progress event")
    }
    let s_ev = wait_completed(&mut giver_progress, TransferDirection::Send, first_job).await;
    assert_eq!(s_ev.done_bytes, mgr_data.len() as u64);
    let r_ev = wait_completed(&mut taker_progress, TransferDirection::Receive, first_job).await;
    assert_eq!(r_ev.done_bytes, mgr_data.len() as u64);
}

#[tokio::test]
async fn cancel_transfer_cancels_clipboard_receive_and_emits_cancelled() {
    let t = Temp::new("cancel-clipboard");
    let data = content(WINDOW as usize * 3, 17);
    let path = t.0.join("big.bin");
    std::fs::write(&path, &data).unwrap();

    let mut pair = pair(None).await;
    pair.giver.offer(Arc::new(LocalFs::new(&[path])));
    let offer = next_offer(&mut pair).await;
    let item = &offer.items()[0];
    let mut file = offer.open(item.path.clone(), item.size, item.mtime);
    let mut taker_progress = pair.taker.progress();

    // 读第一块触发接收流和进度事件
    let mut first_buf = vec![0u8; 4096];
    let n = file.read(&mut first_buf).await.unwrap();
    assert!(n > 0);

    let first_ev = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            match taker_progress.recv().await {
                Ok(ev) if ev.direction == TransferDirection::Receive && ev.job_id.is_none() => {
                    return ev;
                }
                Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                Err(e) => panic!("progress channel closed: {e}"),
            }
        }
    })
    .await
    .expect("expected Receive progress event");

    pair.taker
        .cancel_transfer(TransferDirection::Receive, first_ev.fetch, None);

    // 后续读取（跨过已缓存块后）必须因取消而返回 Closed
    let res = read_all(&mut file).await;
    assert_eq!(res, Err(FileError::Closed));

    let cancelled_ev = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            match taker_progress.recv().await {
                Ok(ev)
                    if ev.direction == TransferDirection::Receive
                        && ev.fetch == first_ev.fetch
                        && ev.state == FsTransferState::Cancelled =>
                {
                    return ev;
                }
                Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                Err(e) => panic!("progress channel closed: {e}"),
            }
        }
    })
    .await
    .expect("expected Cancelled progress event");
    assert_eq!(cancelled_ev.job_id, None);
}

#[test]
fn progress_tracker_uses_two_second_sliding_window_and_ignores_tiny_dt_bursts() {
    let t0 = Instant::now();
    let mut tracker = ProgressTracker::new_at(
        1,
        1,
        None,
        TransferDirection::Send,
        "test.bin".into(),
        60 * 1024 * 1024,
        0,
        t0,
    );

    // 刚起步 1 ms 内突发写入 512 KiB：dt < 200 ms，不应飙出几百 MB/s 假速率
    let ev0 = tracker.update_at(t0 + Duration::from_millis(1), 512 * 1024).unwrap();
    assert_eq!(ev0.speed_bps, 0);

    // 突发后停顿再继续突发（总平均 ~1 MiB/s）：
    // 每 500 ms 传 512 KiB，在 2 s 窗口内应稳定接近 1 MiB/s，而不是 3-4 MiB/s
    let mut t = t0;
    let mut done = 512 * 1024u64;
    let mut last_speed = 0u64;
    for _ in 0..8 {
        t += Duration::from_millis(500);
        done += 512 * 1024;
        if let Some(ev) = tracker.update_at(t, done) {
            last_speed = ev.speed_bps;
        }
    }
    let one_mib = 1024 * 1024;
    assert!(
        (one_mib * 7 / 10..=one_mib * 13 / 10).contains(&last_speed),
        "expected ~1 MiB/s under 2s window, got {last_speed}"
    );
}

#[tokio::test]
async fn activity_hook_fires_on_receive_and_multi_mib_loopback_completes_fast() {
    use std::sync::atomic::{AtomicU64, Ordering};

    let dir = Temp::new("activity-hook");
    let size = 8 * 1024 * 1024;
    let data = content(size, 0x5A);
    let path = dir.0.join("big.bin");
    std::fs::write(&path, &data).unwrap();

    let mut pair = pair(None).await;
    let activity_ticks = Arc::new(AtomicU64::new(0));
    let ticks_c = activity_ticks.clone();
    pair.taker
        .set_activity_hook(Arc::new(move || {
            ticks_c.fetch_add(1, Ordering::Relaxed);
        }));

    pair.giver.offer(Arc::new(LocalFs::new(&[path])));
    let offer = next_offer(&mut pair).await;
    let item = &offer.items()[0];
    let mut remote = offer.open(item.path.clone(), item.size, item.mtime);

    let started = Instant::now();
    let got = read_all(&mut remote).await.unwrap();
    let elapsed = started.elapsed();

    assert_eq!(got.len(), data.len());
    assert_eq!(got, data);
    assert!(
        activity_ticks.load(Ordering::Relaxed) >= (size / airhand_proto::files::CHUNK) as u64,
        "expected activity hook to fire per authenticated frame"
    );
    assert!(
        elapsed < Duration::from_secs(5),
        "8 MiB loopback transfer took too long: {elapsed:?}"
    );
}
