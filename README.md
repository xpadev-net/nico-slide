# プレゼン用コメント表示

Tauri 2 + React + `@xpadev-net/niconicomments@0.4.1`。Windows / macOSの選択した画面にコメントを重ねます。クリック・スクロール・キー入力を背後のアプリに通します。

## 使い方

1. デスクトップアプリを起動。サーバーで新しいセッションを作り、専用の参加URLとQRコードを発行します。
2. 「表示先」で投影用画面を選び、「参加案内を全画面表示」で参加者にQRを案内します。
3. 「受付を開始」を押し、「コメント表示」に切り替えます。プレゼンの上にコメントと小さいQRが表示されます。
4. QRは管理画面でオン／オフでき、四隅から位置を選べます。QRオフは参加案内画面にも適用します。
5. 「非表示」で投影への重ね表示を止め、「コメントを消去」で表示中のコメントを消します。

参加者はインストールやログイン不要です。本文1〜100文字（Unicodeコードポイント、改行不可）、8色・3サイズ・流れる／上下固定を選べます。本文はHTMLとして実行しません。

管理画面を閉じても常駐します。トレイ／メニューバーから管理画面の再表示・表示切替・終了ができます。表示開始やコメント受信ではフォーカスを移しません。

表示切替は **Ctrl+Shift+Space**（macOS: **⌘+Shift+Space**）でも行えます。1画面で参加案内が管理画面を覆った場合にも使えます。トレイから管理画面を開くと、参加案内を一旦非表示にします。ほかのアプリとのキー競合で登録に失敗した場合は管理画面にその旨を表示します。

## 開発・ビルド

Node.js 24、Rust stable、各OSのTauri前提ツールが必要です。WindowsはVisual Studio C++ Build ToolsとWebView2、macOSはXcode Command Line Toolsを利用します。

```sh
git clone https://github.com/xpadev-net/nico-slide.git
cd nico-slide
npm ci
npm run tauri dev

npm run tauri build
```

リポジトリはprivateです。アクセス権のあるGitHubアカウントでcloneしてください。macOSでは先に `xcode-select --install` でCommand Line Toolsを用意し、Node.js 24とRust stableをインストールします。

### macOSでの初回確認

公開サーバーの反映前は「接続設定」で「このPCでサーバーを起動」をオンにし、サーバーURLを `http://localhost:3000` にして新しいセッションを作成してください。スマホから試す場合はURLを `http://MacのLANアドレス:3000` に変更し、同じネットワークから接続します。

表示先を選んで「コメント表示」と「テスト投稿」を試し、次にKeynoteなどを全画面にして表示を確認します。文字とQRの上のクリック・スクロール、矢印キー・Spaceでのスライド送り、⌘+Shift+Spaceでの表示切替を確認してください。参加案内の全画面表示とQRのオン／オフも確認対象です。

サーバー単独起動:

```sh
cargo run -p nico-server
```

`PORT`（既定3000）と `NICO_PUBLIC_URL`（既定 `http://localhost:3000`、PORTに追従）を環境変数で設定します。サーバーは `0.0.0.0` にbindし、投稿画面のHTML/JS/CSSはバイナリに組み込まれています。

管理画面の「接続設定」でサーバーURLを変更できます。「このPCでサーバーを起動」では同じRustサーバーを内蔵起動します。この場合、URL欄は参加用URLの公開オリジンです。LAN利用なら `http://PCのLANアドレス:3000`、トンネル利用ならそのHTTPSオリジンを入力してください。空欄のlocalhost URLは同じPCでの確認用です。

ポート競合は画面に表示され、変更後に再接続できます。設定はOSのアプリ設定フォルダーの `net.xpadev.nico-slide/settings.json` に保存します。管理トークンとコメント履歴はディスクに保存しません。

「接続設定」の「セッションID（任意）」に `conference-2026` などの管理用IDを指定できます。参加URLは管理用IDとは別のランダムIDを使う `/s/{参加ID}` です。新規作成のたびに参加IDを発行し直すため、期限切れやサーバー再起動後に同じ管理用IDを再利用しても、古い参加URLから新しいセッションへの投稿はできません。半角英数字・ハイフン・アンダースコアの1〜64文字で、大文字・小文字を区別します。空欄なら自動生成します。

表示アプリを追加するには、接続中の管理画面で「他の表示アプリ用の管理キーを表示」を押し、セッションIDと管理キーを表示アプリの管理者に共有してください。追加するアプリでは「このPCでサーバーを起動」をオフにし、同じサーバーURL・セッションID・管理キーを入力して「既存セッションに参加」を押します。同じ管理キーを複数の表示アプリで共有できます。接続用トークンは各アプリに個別発行されるため、元のアプリの接続を奪いません。コメントの受信と受付開始・停止は全表示アプリ共通です。

コメント投稿側には参加URL・QRだけを共有します。投稿に管理キーは不要です。セッションIDだけでは表示アプリとしての接続や受付操作はできません（自動生成IDも同様）。管理キーはメモリだけに保持し、設定ファイル・参加URL・QR・公開status・投影画面向けの状態通知には含めません。キーを発行されたアプリの接続中は有効で、未接続・切断から30分で失効します。アプリ再起動後に既存セッションへ参加する場合は、接続中の別アプリからキーを共有してください。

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

## osk-cluster / Cloudflare Tunnel

対応するIaCは `C:/Users/xpadev/IdeaProjects/infra` にあります。

- `k8s/nico-slide/`: Namespace、Deployment、ClusterIP Service、NetworkPolicy。
- `k8s/argocd/apps/osk/nico-slide.yml`: 既存osk Argo CDに追加。
- `terraform/cloudflare/osk.tf`: `nico-slide.xpa.dev` → `http://nico-slide.nico-slide.svc.cluster.local:3000`。

既存のcloudflaredを利用します。新しいトンネルやIngress controllerは不要です。NetworkPolicyはcloudflared namespaceの `app: cloudflared` からだけ3000/TCPへの接続を許可します。サーバーから外への通信は不要です。Cloudflare側でAPIやHTMLのキャッシュを強制しないでください。

サーバーはメモリ内セッションを使うため **replicas: 1 / Recreate** です。更新は発表中を避けてください。水平スケールには共有セッション・配信基盤の追加が必要です。

配置順序:

1. このソースをGitHubリポジトリに配置し、`v0.1.0`タグから `container.yml` で `ghcr.io/xpadev-net/nico-slide-server:0.1.0` をビルド・公開。イメージはクラスタからpull可能にしてください。privateの場合は既存の運用に沿ってpull secretを追加します。
2. infraの変更をレビュー・マージし、Argo CDで `nico-slide` がHealthyになることを確認します。
3. Cloudflare用Terraformのplanで対象ホスト追加を確認し、既存のCI経由で適用します。
4. 公開URLの `/health`、セッション作成、WebSocket接続、スマホからの投稿を確認します。

IaCはローカルでKustomizeの展開確認済みですが、実クラスタへの反映・コンテナ公開・Terraform applyは未実施です。

## 検証

### 異なる拡大率のモニター

表示先は接続中のモニターから1台選択します。Windowsでは表示先の物理ピクセル座標・サイズを使い、macOSでは各モニターの拡大率で論理座標へ変換します。WindowsにmacOSの変換を適用すると、移動前のDPIで再変換されて表示位置や大きさがずれるため、OSごとに処理を分けています。解像度・配置変更は2秒間隔で追従し、選択した画面が切断された場合は表示を停止します。

Windowsの100%・125%・150%・200%の組み合わせ、負の座標、上下配置、DPI変更後のサイズ補正は単体テストで確認しています。2026-10-03のWindows実機確認は1画面（1280×800）での起動・サーバー接続・QRオーバーレイ表示までです。複数画面の実機では、拡大率が異なる画面の相互切替、左・上側への配置、表示中の拡大率変更と抜き差しを追加確認してください。

```sh
npm test
npm run build
cargo test -p nico-server
cargo check -p nico-slide
cargo test -p nico-slide
npx playwright install chromium
npm run test:e2e
```

HTTP/WebSocket結合テストでセッション分離、認証、再接続、受付停止、100件同時投稿、入力検証、通常投稿の1秒以内の配信を検証します。ブラウザーテストはスマホUI、実際のniconicomments描画・消去、QRの位置・オンオフ・参加案内、管理画面の操作を対象にします。ブラウザーテストのTauri IPCはモックであり、ネイティブの操作透過の証明ではありません。

Windows実機では起動・内蔵サーバーのセッション発行・QR表示・透過オーバーレイ・全画面案内・背後の管理ボタンへのクリック到達を確認しました。サーバーの60秒連続試験は600件送信／600件受信で成功しています。描画エンジンは仮想時計で1時間分を進め、保持データに上限があることと再描画可能なことを確認しました（実時間の1時間試験とは別です）。

最終リリースビルドも起動・自動セッション作成まで確認しています。内蔵サーバーのWindowsファイアウォール確認画面で操作確認を中断したため、最終版のグローバルショートカットの実機検証は未完了です。OSの許可設定は変更していません。ローカル検証終了後は接続設定をクラスタ用URLに戻しています。

サーバーの実時間連続試験は `cargo test -p nico-server --test soak -- --ignored --nocapture` で実行できます。既定は1時間、`NICO_SOAK_SECONDS` で短縮できます。

GitHub ActionsでWindows/macOSのビルド、LinuxサーバーテストとDockerビルドを行います。実行結果はリポジトリのActionsタブで確認できます。CIのビルド成功と実機での透過表示・操作確認は別です。

### macOSの署名・公証

`Signed macOS application` ワークフローを手動実行するか、`v*` タグをpushすると、Apple SiliconとIntelに対応するUniversalアプリをDeveloper IDで署名・公証します。通常の `Check` ワークフローとPRチェックでは署名用Secretsを使用しません。

リポジトリのActions Secretsに以下を登録します。秘密鍵やパスワードはリポジトリ、ログ、Issueに保存しないでください。

- `APPLE_CERTIFICATE`: 秘密鍵を含むDeveloper ID Application証明書の `.p12` をbase64化した値。
- `APPLE_CERTIFICATE_PASSWORD`: `.p12` のエクスポートパスワード。
- 公証は `APPLE_API_KEY`（Key ID）、`APPLE_API_ISSUER`（Issuer ID）、`APPLE_API_PRIVATE_KEY`（`.p8` の内容）を登録します。Team APIキーを使用します。
- APIキーの代わりに `APPLE_ID`、`APPLE_PASSWORD`（Apple IDの通常のパスワードではなくアプリ用パスワード）、`APPLE_TEAM_ID` を登録することもできます。

Apple Developerサイトからダウンロードした `.cer` だけでは署名できません。証明書の作成に使った秘密鍵と組み合わせた `.p12` が必要です。詳細は[TauriのmacOS署名手順](https://v2.tauri.app/distribute/sign/macos/)を参照してください。

成功時の `nico-slide-macos-signed-universal` Artifactには、署名・公証済みの `.app` を格納したZIPとDMGが入ります。ワークフローは署名、Gatekeeper、公証チケット、両CPU向け実行ファイルを検証し、一時キーチェーンと認証ファイルを終了時に削除します。

実機受け入れチェック:

- Windows PowerPoint・ブラウザー、macOS Keynote・PowerPoint・ブラウザーの全画面スライドへの重ね表示。
- 文字とQRの上でもクリック・スクロールが通り、矢印・Space・プレゼンリモコンでスライド送りができること。
- モニターの解像度・拡大率変更と切断、トレイからの復帰。
- 100人相当の参加端末、1時間連続運転時のCPU・メモリ・描画遅延。

macOS実機、PowerPoint/Keynote、プレゼンリモコン、モニター抜き差し、1時間の実時間連続試験は未検証です。macOSは透過にprivate API設定を使用するため、Mac App Store経由ではなく直接配布を想定しています。署名・公証の認証情報は含みません。

HTTPの4xx/5xx応答はメソッド・ルートのテンプレート・ステータスを標準エラーに記録します。セッションID・管理トークン・投稿本文はログに出しません。

## ライセンス

本プロジェクトは [MIT License](LICENSE) で公開します。依存ライブラリにはそれぞれのライセンスが適用されます。
