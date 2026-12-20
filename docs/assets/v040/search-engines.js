// Japanese and English group labels, followed by names and optional search aliases.
// See also https://docs.searxng.org/user/configured_engines.html
const contactSearchEngines = [
  ['ウェブ検索', 'Web search', `HeSearch|ヒーサーチ ヘサーチ ヘイサーチ
Google|グーグル Google Search グーグル検索
Microsoft Bing|Bing ビング マイクロソフト
Yahoo! JAPAN|Yahoo ヤフー ジャパン Yahoo Japan ヤフー検索
DuckDuckGo|ダックダックゴー DDG
Brave Search|Brave ブレイブ ブレイヴ
Yahoo! Search|ヤフー
Ecosia|エコシア
Startpage|スタートページ
Kagi|カギ キーギ
Qwant|クワント
Mojeek|モジーク
Swisscows
MetaGer
Gibiru
Dogpile
AOL Search
Ask.com
WebCrawler
InfoSpace
Lycos
Excite
Search.com
Yippy
Ixquick`],
  ['各国・地域の検索', 'Regional search', `Baidu|百度 バイドゥ
Yandex|Яндекс ヤンデックス
NAVER|네이버 ネイバー
Daum|다음 ダウム
Sogou|搜狗
360 Search|好搜 360搜索 so.com
Shenma|神马搜索
Quark|夸克
Toutiao Search|头条搜索
Petal Search|Huawei ファーウェイ
Seznam.cz
Cốc Cốc
Mail.ru
Rambler
Goo|グー
BIGLOBE|ビッグローブ
@nifty|ニフティ
Rakuten Web Search|楽天ウェブ検索 楽天
au Webポータル
dメニュー|ドコモ
Yahoo! Taiwan|奇摩
Yahoo! Hong Kong|香港
Onet
Walla!
Najdi.si
SAPO
Yaani
Yep|Ahrefs`],
  ['AI検索・質問応答', 'AI search and answers', `ChatGPT Search|OpenAI サーチジーピーティー
Perplexity|パープレキシティ
Google AI Mode|Google AIモード
Gemini|ジェミニ
Microsoft Copilot|コパイロット
Claude|Anthropic クロード
Grok|xAI
You.com
Phind
Andi
Felo|フェロー
Genspark|ジェンスパーク
天工AI|Tiangong
秘塔AI搜索|Metaso
Komo
Exa
Tavily
WolframAlpha|Wolfram Alpha
iAsk.Ai
Consensus
Elicit
Scite
Semantic Scholar`],
  ['メタ検索・独立系・プライバシー', 'Metasearch, independent and private search', `SearXNG
Searx
YaCy
Whoogle Search
4get
LibreX
LibreY
Marginalia Search
Wiby
Kagi Small Web
Million Short
Search My Site
Lilo
OceanHero
GOOD Search
GiveWater
Givero
Presearch
Disconnect Search
MetaCrawler
eTools.ch
Freespoke
Right Dao
Entireweb
GigaBlast
Mwmbl
Stract
Seekr
Torry
Lukol`],
  ['論文・百科事典・資料', 'Research, reference and archives', `Wikipedia|ウィキペディア
Google Scholar|グーグルスカラー
Google Books|グーグルブックス
Google Patents|特許
CiNii Research|サイニィ
J-STAGE
国立国会図書館サーチ|NDL Search
ジャパンサーチ|Japan Search
J-PlatPat|特許情報プラットフォーム
コトバンク|Kotobank
Weblio|ウェブリオ
JapanKnowledge
PubMed
arXiv
OpenAlex
BASE
CORE
Crossref
DOAJ
JSTOR
WorldCat
Open Library
Internet Archive
Wayback Machine
Europeana
OpenAIRE
ResearchGate
Wikidata
Wiktionary
Britannica
ERIC
DBLP
Lens.org
Openverse`],
  ['画像・動画・ニュース・地図', 'Images, video, news and maps', `Google Images|Google画像検索
Google Lens|グーグルレンズ
Bing Images|Bing画像検索
Yandex Images
TinEye
SauceNAO
Wikimedia Commons
Flickr
Unsplash
Pixabay
Pinterest
YouTube|ユーチューブ
Vimeo
ニコニコ動画|Niconico
TikTok
Google News|グーグルニュース
Yahoo!ニュース
Bing News
Google Maps|グーグルマップ 地図
Apple Maps|アップルマップ
Yahoo!マップ
OpenStreetMap|OSM Nominatim
Mapion|マピオン
地理院地図`],
  ['コード・製品・コミュニティ', 'Code, products and communities', `GitHub Code Search
GitLab
Sourcegraph
grep.app
Stack Overflow
MDN Web Docs
npm
PyPI
crates.io
Hacker News Search|Algolia
Reddit
X Search|Twitter ツイッター
Yahoo!リアルタイム検索
Yahoo!知恵袋
Amazon
楽天市場|Rakuten
Yahoo!ショッピング
価格.com|カカクコム
Google Shopping`],
  ['過去の検索サービス', 'Historical search services', `AltaVista
AlltheWeb
Infoseek
MSN Search
Windows Live Search
Blekko
Cuil
Northern Light
Teoma
HotBot
WiseNut
Neeva
Technorati
Clusty
Inktomi
ODP / DMOZ
Google Code Search
Yahoo!カテゴリ
フレッシュアイ|Fresheye`]
]
