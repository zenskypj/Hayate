// Practical notes shown on the individual pages.
pub(super) fn guide(id: &str) -> &'static str {
    match id.trim_start_matches("module_") {
        "translation" => {
            crate::ui!(
                "アシスタントで翻訳を選択します。訳文を閉じるには「原文に戻す」を押します。",
                "Select Translate in the assistant. Select Show original to close the translation."
            )
        }
        "gestures" => crate::ui!(
            "ページ上でマウスの戻るボタンか進むボタンを押します。",
            "Press the back or forward button on your mouse over a page."
        ),
        "extension_store" => crate::ui!(
            "対応ストアの商品ページで追加を選択し、権限を確認します。",
            "Choose Add on a supported store listing and review the permissions."
        ),
        "diagnostics" => {
            crate::ui!(
                "KAZE_LOG=unsupported を指定して起動します。プライベートでは記録しません。",
                "Start with KAZE_LOG=unsupported. Private windows are excluded."
            )
        }
        "setup_motion" => crate::ui!(
            "動きを減らすときはオフにしてセットアップを開きます。",
            "Turn this off before opening setup to reduce motion."
        ),
        "setup_sound" => crate::ui!(
            "静かな場所ではオフにしてセットアップを開きます。",
            "Turn this off before opening setup for a quieter experience."
        ),
        "character" => crate::ui!(
            "アシスタントの設定でキャラクターを選択します。",
            "Choose a character in Assistant settings."
        ),
        "tabs" => {
            crate::ui!(
                "新しいページを追加するには＋を押します。オンの間は、新しい表示先を指定したリンクが新規タブで開きます。オフのときの動作は「ブラウザー機能」で選べます。",
                "Press + to open a page. Links requesting a new window open in a tab. When tabs are off, choose what happens under Browser features."
            )
        }
        "workspaces" => {
            crate::ui!(
                "かばんを押し、名前を入力して「新規作成」を押します。一覧から選ぶと、その場所で最後に使ったタブに戻ります。「標準」以外は名前を変更できます。最後のタブを閉じると一覧から消えます。",
                "Click the briefcase, enter a name and choose Create. Selecting a workspace restores its last active tab. You can rename any workspace except Default. Closing its last tab removes the workspace."
            )
        }
        "split" => {
            crate::ui!(
                "分割ボタンを押して右側に表示するタブを選びます。中央の仕切りを左右にドラッグして幅を調整できます。残したいページをクリックし、もう一度分割ボタンを押すと通常表示に戻ります。",
                "Click Split and choose a tab for the right side. Drag the divider to adjust widths. Select the page to keep and click Split again to exit."
            )
        }
        "preload" => {
            crate::ui!(
                "同じオリジンの HTTPS リンクに約0.5秒ポインターを置くと、認証情報なしで1件を先読みします。クエリ付きの URL とリダイレクト先は対象外です。",
                "Hover over a same-origin HTTPS link for half a second to preload one page without credentials. URLs with queries and redirects are excluded."
            )
        }
        "tab_search" => {
            crate::ui!(
                "タブが増えたらタブバーの虫眼鏡を押し、覚えている語を入力します。一覧から選ぶとそのタブに戻れます。",
                "Click the magnifier in the tab bar, type part of a title or URL and select a match."
            )
        }
        "restore" => {
            crate::ui!(
                "次の起動時に前の作業へ戻りたいときに選びます。送信前のフォームや作業中の文書は終了前に保存してください。",
                "Resume where you left off on startup. Save forms and documents before quitting."
            )
        }
        "reopen" => {
            crate::ui!(
                "間違ってタブを閉じたら Ctrl+Shift+T で開き直します。入力中の内容は戻らない場合があります。",
                "Press Ctrl+Shift+T to reopen a closed tab. Unsaved input may be lost."
            )
        }
        "navigation" => {
            crate::ui!(
                "リンクをたどった後に左矢印で戻り、右矢印で進みます。単一ページでも利用できます。",
                "Use the left and right arrows to go back and forward, even in single-page mode."
            )
        }
        "reload" => {
            crate::ui!(
                "更新された記事や時刻表を見たいときに再読み込みします。入力中の内容は先に保存してください。",
                "Reload to see updated articles or schedules. Save any edits first."
            )
        }
        "menu" => {
            crate::ui!(
                "ツールバーのメニューを開いて保存や印刷などの操作を選びます。必要な操作が見つからないときは、該当モジュールを確認してください。",
                "Open the toolbar menu to save, print and more. Check the relevant module if an action is missing."
            )
        }
        "suggestions" => {
            crate::ui!(
                "アドレスバーにサイト名の一部を入力します。候補を表示したくない場合はオフにしても URL の直接入力は使えます。",
                "Type part of a site name. You can still enter URLs directly with suggestions off."
            )
        }
        "search" => {
            crate::ui!(
                "アドレスバーに調べたい言葉を入力して Enter を押します。利用するサービスは設定の「検索」で選びます。",
                "Enter a query in the address bar and press Enter. Choose a provider under Search."
            )
        }
        "autofill" => {
            crate::ui!(
                "登録先のログインフォームを開き、保存済みの情報を選びます。共有画面で入力候補を見せたくないときはオフにできます。",
                "Open a saved login page and choose an account. Turn this off to hide suggestions during screen sharing."
            )
        }
        "download_history" => {
            crate::ui!(
                "再起動後にも取得したファイルを探したいときに使います。ダウンロード先のファイル本体と履歴は別に管理されます。",
                "Find files after restarting. Download history is managed separately from the files."
            )
        }
        "audio" => {
            crate::ui!(
                "対応する音声ファイルへのリンクを開いて再生します。音が出ない場合は出力先と端末の音量も確認してください。",
                "Follow a link to a supported audio file. Check your output device and volume if silent."
            )
        }
        "video" => {
            crate::ui!(
                "対応する動画へのリンクを開きます。映像が乱れる場合はハードウェアアクセラレーションをオフにして再読み込みを試せます。",
                "Open a supported video. If playback is distorted, try turning off hardware acceleration and reloading."
            )
        }
        "captions" => {
            crate::ui!(
                "字幕を含む動画を開いて字幕を選びます。音声から字幕を自動生成する機能は含みません。",
                "Select a subtitle track on a video that provides one. Hayate does not generate subtitles."
            )
        }
        "home_search" => {
            crate::ui!(
                "ホームに表示される検索欄を使います。アドレスバーからの検索とは別々に切り替えられます。",
                "Use the search box on Home. Address bar search has a separate switch."
            )
        }
        "wallpaper" => {
            crate::ui!(
                "ホームを開いて背景を確認します。単色の画面で作業を始めたいときはオフにしてください。",
                "Open Home to see your background. Turn this off to start with a solid color."
            )
        }
        "frequent" => {
            crate::ui!(
                "何度か訪れたページをホームから直接開けます。画面共有の前にサイトの一覧だけを隠すこともできます。",
                "Open frequently visited pages from Home. Hide the list before sharing your screen."
            )
        }
        "bookmarks" => {
            crate::ui!(
                "残しておきたいページでしおりを押します。いつも使うリンクを並べるにはブックマークバーも有効にしてください。",
                "Click the bookmark icon on a page to save it. Enable the bookmarks bar for quick access."
            )
        }
        "history" => {
            crate::ui!(
                "訪れた URL を後から検索したいときに有効にします。過去の記録を消す場合は設定の「閲覧データ」を使います。",
                "Save URLs for later searches. Use Browsing data to delete earlier records."
            )
        }
        "history_list" => {
            crate::ui!(
                "以前見たページを開き直すときに使います。新しい訪問を残したくない場合は「閲覧履歴の記録」をオフにしてください。",
                "Reopen pages from history. Turn off Record browsing history to stop saving visits."
            )
        }
        "find" => {
            crate::ui!(
                "Ctrl+F で検索欄を開いて文字を入力します。文書内に同じ語が複数あれば、前後の一致へ移動できます。",
                "Press Ctrl+F and type to find text. Move between results with the arrows."
            )
        }
        "downloads" => {
            crate::ui!(
                "ファイルへのリンクを開き、保存先を確認してダウンロードします。次回にも一覧を残すには履歴もオンにします。",
                "Open a file link and choose where to save it. Enable download history to keep the list after restarting."
            )
        }
        "passwords" => {
            crate::ui!(
                "保存したログイン情報は鍵のアイコンから管理します。ページへの入力を補助するには自動入力も有効にします。",
                "Use the key icon to manage logins. Enable autofill to use them in forms."
            )
        }
        "extensions" => {
            crate::ui!(
                "拡張機能の管理画面で必要な拡張だけを選んでください。導入時にはアクセス先や要求される権限を確認します。",
                "Enable only the extensions you need. Review site access and permissions when installing."
            )
        }
        "console" => {
            crate::ui!(
                "F12 で開発者ツールを開き、警告・エラーや通信を絞り込めます。「要素 (DOM)」では CSS セレクターを入力して Enter で調査します。共有前に個人情報を確認してください。",
                "Press F12 to filter issues or network logs. In Elements (DOM), enter a CSS selector and press Enter. Check for private information before sharing."
            )
        }
        "updates" => {
            crate::ui!(
                "新しいリリースの確認を自動化します。オフで使う場合は配布元で更新情報を定期的に確認してください。",
                "Check automatically for new releases. If disabled, check the download page regularly."
            )
        }
        "windows" => {
            crate::ui!(
                "別のモニターで開きたいときに使います。複数タブをオフにした構成では、リンク先を別ウィンドウで開く設定も選べます。",
                "Open a window on another monitor. With tabs off, you can also open links in separate windows."
            )
        }
        "context" => {
            crate::ui!(
                "ページの余白やリンクを右クリックします。表示できる操作は対象や有効なモジュールによって変わります。",
                "Right-click a link or the page background. Actions vary with the target and enabled modules."
            )
        }
        "print" => crate::ui!(
            "印刷したいページを開き、印刷画面でプリンターと用紙の設定を確認して出力します。",
            "Open the page and check printer and paper settings before printing."
        ),
        "source" => {
            crate::ui!(
                "調査したいページのソースを開きます。スクリプトで変更された現在の表示とは内容が異なる場合があります。",
                "View the original page source. Scripts may have changed the displayed page."
            )
        }
        "fullscreen" => {
            crate::ui!(
                "F11 で全画面に切り替え、もう一度押して戻ります。プレゼンテーションや読書に便利です。",
                "Press F11 to enter or leave full screen for reading or presentations."
            )
        }
        "autoscroll" => {
            crate::ui!(
                "リンク以外の余白を中クリックし、ポインターを上下に動かします。基点からの距離で速度が変わります。",
                "Middle-click away from links, then move up or down. Distance controls speed."
            )
        }
        "tab_menu" => {
            crate::ui!(
                "タブの見出しを右クリックして操作を選びます。ページ上の右クリックメニューとは別に設定できます。",
                "Right-click a tab for actions. This menu is independent of the page context menu."
            )
        }
        "pin" => {
            crate::ui!(
                "毎日使うページのタブを右クリックして固定します。不要になったときは同じメニューから解除できます。",
                "Right-click a tab to pin it. Use the same menu to unpin it."
            )
        }
        "private_window" => {
            crate::ui!(
                "一時的な閲覧を始める前に専用のウィンドウを開きます。ネットワーク上で匿名になる機能ではありません。",
                "Open a private window before browsing. This does not make you anonymous on the network."
            )
        }
        "save_page" => {
            crate::ui!(
                "表示中のページをファイルとして保存します。通信を必要とする動的な部分はオフラインで再現できないことがあります。",
                "Save the page as a file. Parts that need a connection may not work offline."
            )
        }
        "task_manager" => {
            crate::ui!(
                "ブラウザが重いと感じたら、作業中のページと負荷の関係を確認します。ページを閉じる前に作業内容を保存してください。",
                "Check which pages are slowing down the browser. Save your work before closing a page."
            )
        }
        "site_apps" => {
            crate::ui!(
                "使いたいサイトを開いてアプリとして登録します。頻繁に利用するサイトの起動をまとめて管理できます。",
                "Open a site and add it as an app. Manage your favorite site apps together."
            )
        }
        "external_browser" => {
            crate::ui!(
                "表示を比較したいときに URL を別のブラウザに渡します。ログイン状態や入力内容は引き継がれません。",
                "Send the URL to another browser to compare pages. Sign-ins and form entries stay here."
            )
        }
        "pdf" => {
            crate::ui!(
                "PDF へのリンクから文書を開きます。ダウンロードして保存したい場合はダウンロード機能も確認してください。",
                "Follow a PDF link to read a document. Enable downloads to save it."
            )
        }
        "webrtc" => {
            crate::ui!(
                "通話サービスなどの対応ページで接続します。映像や音声を送るときは必要な機器とサイト権限を個別に確認します。",
                "Connect on a supported site such as a calling service. Check device and site permissions separately for audio and video."
            )
        }
        "screen_share" => {
            crate::ui!(
                "サイトで共有開始を押し、宛先と画面を確認します。通知や他のアプリも映ります。音声は含みません。ツールバーの「画面共有を停止」またはこの設定をオフにして終了します。タブを切り替えても終了します。",
                "Check the recipient and screen before sharing. Other apps and notifications are visible. Audio is excluded. Stop from the toolbar, turn this off or switch tabs."
            )
        }
        "camera" => {
            crate::ui!(
                "映像を使うサイトでカメラを選び、利用を許可します。映像が出ないときは OS のカメラ設定も確認してください。",
                "Choose a camera and grant access on the site. Check system camera permissions if needed."
            )
        }
        "microphone" => {
            crate::ui!(
                "音声を送信するページでマイクを選び、利用を許可します。会議の前に OS の入力レベルも確認してください。",
                "Choose a microphone and grant site access. Check input levels before a call."
            )
        }
        "notifications" => {
            crate::ui!(
                "通知を受けたいサイトで許可を選びます。ブラウザに加えて OS 側の通知設定も確認してください。",
                "Allow notifications on sites you trust. Check system notification settings too."
            )
        }
        "update_notifications" => {
            crate::ui!(
                "自動確認で見つかった更新のお知らせを受け取ります。通知だけ止めたい場合は自動確認をオンのままにできます。",
                "Get alerts for available updates. You can disable alerts while keeping automatic checks on."
            )
        }
        "zoom" => {
            crate::ui!(
                "小さい文字のページだけを拡大できます。最初から倍率を変えたい場合は外観の既定倍率を調整します。",
                "Zoom individual pages or set the default under Appearance."
            )
        }
        "bookmarks_bar" => {
            crate::ui!(
                "「常に表示」「新規タブのみ」「表示しない」から選びます。ラベル幅や間隔は「モジュール設定」で調整できます。",
                "Choose Always, New tabs only or Never. Adjust spacing and title width under Module settings."
            )
        }
        "prewarm_tabs" => {
            crate::ui!(
                "新規タブをよく開くならオン、待機中のメモリを抑えるならオフにします。リンク先の先読みとは独立しています。",
                "Turn on for frequent new tabs or off to save idle memory. Link preloading is separate."
            )
        }
        "discard_after_minutes" => {
            crate::ui!(
                "背景に回ってから休止するまでの時間を選びます。再表示時に通信が必要になるため、オフライン作業の前には設定を確認してください。",
                "Set the idle time before a background tab suspends. Resuming may need a connection, so check before going offline."
            )
        }
        "video_acceleration" => {
            crate::ui!(
                "対応する GPU とドライバーがある場合に使います。設定を変えたら動画ページを開き直してください。",
                "Use with a supported GPU and driver. Reopen video pages after changing this setting."
            )
        }
        "ai_sidebar" => {
            crate::ui!(
                "端末内モードで記事を開き、「このページを要約」で対象サイトを確認します。貼り付けた文章を要約するには「要約：」の後に文章を貼り付けます。外部 AI を使う場合だけ「AI 接続」を選び、送信する内容を確認します。",
                "In on-device mode, choose Summarize this page and check the target site. For pasted text, type “Summarize:” first. Choose AI connection only for external AI and review what you share."
            )
        }
        _ => unreachable!("missing guide: {id}"),
    }
}
