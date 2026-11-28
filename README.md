# Nico Slide

プレゼンテーションの上に、聴衆から届いたコメントをニコニコ動画風に流すデスクトップアプリです。

発表者がセッションを作ると参加用のQRコードが発行されます。聴衆はスマートフォンでQRを読み取り、アプリのインストールやログインなしでコメントを送れます。届いたコメントは、選択した画面の上に透過オーバーレイとして表示されます。クリック・スクロール・キー入力は背後のアプリ（PowerPointやKeynoteなど）にそのまま通るので、スライド操作の邪魔になりません。

Tauri 2 + React で作られ、描画には [`@xpadev-net/niconicomments`](https://github.com/xpadev-net/niconicomments) を使用しています。Windows / macOS に対応しています。

## 特長

- **参加は読み取るだけ**: 参加者はQRコードからブラウザーで投稿します。インストール・ログイン不要です。
- **背後のアプリを邪魔しない**: オーバーレイはクリック・スクロール・キー入力を透過します。表示開始やコメント受信でもフォーカスを奪いません。
- **ニコニコ動画風の描画**: 本文1〜100文字、8色・3サイズ・流れる／上下固定を選べます。本文はHTMLとして実行しません。
- **投影先を選べる**: 接続中のモニターから表示先を選べます。異なる拡大率のモニターにも対応します。
- **QRコードの常時表示**: 表示中のオーバーレイにも小さなQRを出せます。四隅から位置を選べ、オン／オフも切り替えられます。
- **常駐とショートカット**: 管理画面を閉じてもトレイ／メニューバーに常駐します。**Ctrl+Shift+Space**（macOS: **⌘+Shift+Space**）で表示を切り替えられます。
- **複数の表示アプリ**: 同じセッションに複数台の表示アプリをつなげられます。
- **セルフホスト可能**: サーバーはRust製の単一バイナリ（Dockerイメージあり）で、アプリに内蔵して起動することもできます。

## ダウンロード

[Releases](https://github.com/xpadev-net/nico-slide/releases) から最新版を入手してください。

| OS | 配布物 |
|---|---|
| macOS（Apple Silicon / Intel） | Universalアプリ（`.zip`、`.dmg`）。Developer IDで署名・公証済みです。 |
| Windows | インストーラー（`.exe` / `.msi`）。コード署名はしていないため、SmartScreenの警告が出る場合があります。 |

macOSは透過表示にprivate API設定を使用するため、Mac App Store経由ではなく直接配布です。

## 使い方

1. アプリを起動します。サーバーに新しいセッションを作り、専用の参加URLとQRコードが発行されます。
2. 「表示先」で投影用の画面を選び、「参加案内を全画面表示」で参加者にQRを案内します。
3. 「受付を開始」を押し、「コメント表示」に切り替えます。プレゼンの上にコメントと小さなQRが表示されます。
4. QRは管理画面でオン／オフでき、四隅から位置を選べます。QRオフは参加案内画面にも適用します。
5. 「非表示」で重ね表示を止め、「コメントを消去」で表示中のコメントを消します。

管理画面を閉じても常駐します。トレイ／メニューバーから管理画面の再表示・表示切替・終了ができます。

表示切替は **Ctrl+Shift+Space**（macOS: **⌘+Shift+Space**）でも行えます。1画面で参加案内が管理画面を覆った場合にも使えます。トレイから管理画面を開くと、参加案内を一旦非表示にします。ほかのアプリとのキー競合で登録に失敗した場合は管理画面にその旨を表示します。

### 接続設定

既定のサーバーは `https://nico-slide.xpa.dev` です。管理画面の「接続設定」で変更できます。

- **このPCでサーバーを起動**: 同じRustサーバーをアプリに内蔵して起動します。この場合、URL欄は参加用URLの公開オリジンです。LAN利用なら `http://PCのLANアドレス:3000`、トンネル利用ならそのHTTPSオリジンを入力してください。空欄のlocalhost URLは同じPCでの確認用です。
- **セッションID（任意）**: `conference-2026` などの管理用IDを指定できます。半角英数字・ハイフン・アンダースコアの1〜64文字で、大文字・小文字を区別します。空欄なら自動生成します。参加URLは管理用IDとは別のランダムIDを使う `/s/{参加ID}` で、新規作成のたびに発行し直します。
- ポート競合は画面に表示され、変更後に再接続できます。設定はOSのアプリ設定フォルダーの `net.xpadev.nico-slide/settings.json` に保存します。管理トークンとコメント履歴はディスクに保存しません。

表示アプリを追加するには、接続中の管理画面で「他の表示アプリ用の管理キーを表示」を押し、セッションIDと管理キーを表示アプリの管理者に共有してください。追加するアプリでは「このPCでサーバーを起動」をオフにし、同じサーバーURL・セッションID・管理キーを入力して「既存セッションに参加」を押します。同じ管理キーを複数の表示アプリで共有でき、接続用トークンは各アプリに個別発行されるため元のアプリの接続を奪いません。コメントの受信と受付開始・停止は全表示アプリ共通です。

コメント投稿側には参加URL・QRだけを共有します。投稿に管理キーは不要です。管理キーはメモリだけに保持し、設定ファイル・参加URL・QR・公開status・投影画面向けの状態通知には含めません。キーを発行されたアプリの接続中は有効で、未接続・切断から30分で失効します。アプリ再起動後に既存セッションへ参加する場合は、接続中の別アプリからキーを共有してください。

## ソースからビルド

Node.js 24、Rust stable、各OSのTauri前提ツールが必要です。WindowsはVisual Studio C++ Build ToolsとWebView2、macOSはXcode Command Line Tools（`xcode-select --install`）を利用します。

```sh
git clone https://github.com/xpadev-net/nico-slide.git
cd nico-slide
npm ci
npm run tauri dev    # 開発起動

npm run tauri build  # リリースビルド
```

### ローカルで動作確認する

「接続設定」で「このPCでサーバーを起動」をオンにし、サーバーURLを `http://localhost:3000` にして新しいセッションを作成してください。スマホから試す場合はURLを `http://MacのLANアドレス:3000`（Windowsでは `http://PCのLANアドレス:3000`）に変更し、同じネットワークから接続します。

表示先を選んで「コメント表示」と「テスト投稿」を試し、次にKeynoteやPowerPointなどを全画面にして表示を確認します。文字とQRの上のクリック・スクロール、矢印キー・Spaceでのスライド送り、表示切替ショートカットを確認してください。

### サーバー単独起動

```sh
cargo run -p nico-server
```

`PORT`（既定3000）と `NICO_PUBLIC_URL`（既定 `http://localhost:3000`、PORTに追従）を環境変数で設定します。サーバーは `0.0.0.0` にbindし、投稿画面のHTML/JS/CSSはバイナリに組み込まれています。

Dockerイメージは `ghcr.io/xpadev-net/nico-slide-server` として公開します（リリースタグごとにビルドされます）。サーバーはメモリ内セッションを使うため、複数レプリカでの水平スケールには対応していません。更新は発表中を避けてください。

### テスト

```sh
npm test
npm run build
cargo test -p nico-server
cargo check -p nico-slide
cargo test -p nico-slide
npx playwright install chromium
npm run test:e2e
```

HTTP/WebSocket結合テストでセッション分離、認証、再接続、受付停止、同時投稿、入力検証、配信遅延を検証します。ブラウザーテストはスマホUI、niconicomments描画・消去、QRの位置・オンオフ、管理画面の操作を対象にします。ブラウザーテストのTauri IPCはモックのため、ネイティブの操作透過の確認にはなりません。サーバーの実時間連続試験は `cargo test -p nico-server --test soak -- --ignored --nocapture` で実行できます（既定1時間、`NICO_SOAK_SECONDS` で短縮可）。

## リリース手順（メンテナー向け）

Actionsの **Release** ワークフローを手動実行し、`patch` / `minor` / `major` を選びます。バージョン更新（`package.json`、`package-lock.json`、`src-tauri/tauri.conf.json`、`Cargo.toml`、`Cargo.lock`）のコミットとタグ作成を行い、続けて署名済みmacOSビルド、Windowsビルド、サーバーイメージのワークフローを起動します。ビルド成果物は下書きのGitHub Releaseに添付されます。ビルド完了後、添付された成果物を確認し、GitHubの画面から下書きを手動で公開してください。

macOSの署名・公証には、Actions Secretsに以下の登録が必要です（秘密鍵やパスワードはリポジトリ・ログ・Issueに保存しないでください）。

- `APPLE_CERTIFICATE`: 秘密鍵を含むDeveloper ID Application証明書の `.p12` をbase64化した値。
- `APPLE_CERTIFICATE_PASSWORD`: `.p12` のエクスポートパスワード。
- 公証は `APPLE_API_KEY`（Key ID）、`APPLE_API_ISSUER`（Issuer ID）、`APPLE_API_PRIVATE_KEY`（`.p8` の内容）、またはAPIキーの代わりに `APPLE_ID`、`APPLE_PASSWORD`（アプリ用パスワード）、`APPLE_TEAM_ID`。

詳細は[TauriのmacOS署名手順](https://v2.tauri.app/distribute/sign/macos/)を参照してください。

## サーバーAPI

| メソッド・パス | 機能 |
|---|---|
| `POST /api/sessions` | セッション発行。任意で `{"id":"conference-2026"}` を指定。既存IDに参加する場合は `Authorization: Bearer {管理キー}` 必須。`id`, `token`, `participant_url` を返す |
| `GET /s/{participant_id}` | 参加者の投稿画面 |
| `GET /api/sessions/{participant_id}/status` | `connected`, `accepting` |
| `POST /api/sessions/{participant_id}/comments` | `{text,color,size,position}` を受理。202と`{id,accepted:true}` |
| `GET /api/sessions/{id}/presenter` | WebSocket。`Authorization: Bearer {token}` 必須 |
| `GET /health` | ヘルスチェック |

WebSocketは1セッションにつき複数の表示アプリを接続できます。追加アプリは既存アプリの管理キー（`token`）をAuthorizationヘッダーに指定し、同じIDで `POST /api/sessions` を呼んで個別の接続トークンを取得してください。1接続トークンにつき同時接続は1台です。管理キー付きで存在しないセッションを指定した場合は404とし、新規作成しません。管理操作は `{"type":"set_accepting","accepting":true}`、応答は `{"type":"status","connected":true,"accepting":true}`、コメントは `{"type":"comment","comment":{"id":"…","text":"…","color":"white","size":"medium","position":"flow"}}` です。tokenは参加URL・QR・公開statusに含めません。

`participant_id` は返された `participant_url` の末尾から取得します。投稿・statusには参加ID、表示アプリの接続には管理用の `id` を使います。管理用IDを参加IDとして受け付ける互換経路はありません。旧参加URLは使えなくなるため、更新後は新しいQRを配布してください。

旧サーバーはIDだけで管理トークンを発行するため、アプリだけでなくサーバーも更新してください。既存IDへのキーなし参加を行う旧アプリは、新サーバーでは401になります。

受付停止は **409 Conflict**、不正入力は400、本文リクエスト上限4KiB超過は413、混雑時は429です。セッションが存在しない／期限切れなら404、認証不備は401、同じ管理トークンで接続中なら409です。サーバー容量不足は503です。

- 全表示アプリの接続断から30分でセッション失効。1台でも接続中は維持します。再起動すると全セッションが終了します。
- アプリは同じセッションへ自動再接続します。復帰後は管理画面から受付を再開します。失効した場合は新規セッションを作成します。
- 初期値: 最大100セッション、各セッション最大100管理トークン（未接続・切断から30分で失効）、全体で毎分20回のセッション作成・参加、各セッション毎秒20件の投稿、各表示アプリの送信キュー128件（遅いアプリの混雑はほかのアプリへの配信を妨げません）。大量投稿は429で返し、ブラウザーは本文を保持します。
- 非表示中・参加案内表示中・切断中のコメントを後から再生しません。
- 描画データは10秒分・最大200件を保持し、60秒ごとに描画エンジンを再作成します。履歴や画像キャッシュが発表時間に比例して増えない設計です。
- HTTPの202は受付完了を意味します。接続断や画面非表示などによって実際には投影されない場合があります。

## 動作確認の状況

- 単体・結合・ブラウザーテストはCIで実行しています。CIのビルド成功と実機での透過表示・操作確認は別です。
- Windows実機では、起動・内蔵サーバーのセッション発行・QR表示・透過オーバーレイ・全画面案内・背後のボタンへのクリック到達を確認しています。
- 未検証: macOS実機、PowerPoint/Keynote、プレゼンリモコン、複数モニターの抜き差しや拡大率変更、1時間の実時間連続運転。

## ライセンス

[MIT License](LICENSE) で公開します。依存ライブラリにはそれぞれのライセンスが適用されます。
