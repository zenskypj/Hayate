# Extensions and site apps

[日本語](../../docs-ja/guide/extensions-apps.md) · [User guide](README.md)

A bookmark opens a page. A site app adds a launch entry for a supported site. An extension can read or change sites it has access to. Use the least powerful of the three that does what you need.

## Install one extension and verify one action

1. In a normal window, open the publisher's listing on Firefox Add-ons or the Chrome Web Store. Check the publisher and requested access. A trusted store verifies where a package came from; that doesn't tell you that you need to grant every permission.
2. Use the install action on the listing if it is available. Hayate may recognize a supported store’s installation request and show **Extension permissions** (拡張機能の権限). Read that dialog before approving. Saving an extension package as a file does not by itself install it. Decline if you don't see why an extension needs the sites or data it wants.
3. From the toolbar’s **Extensions** (拡張機能) button, open **Manage extensions** (拡張機能を管理), or enter `hayate:extensions`, then check that the entry is enabled. Open a non-sensitive page within its site rules and test one specific action. Restarting in a private window isn't a way to make it work there; private windows don't load extensions.
4. If it does nothing, confirm that the extension is enabled and matches the page. Hayate implements parts of the stores' extension APIs, not every option, button, or background behavior. Disable or remove an unneeded extension rather than repeatedly approving broader access. Recheck permissions when an update requests more.

## Add a site as a launch entry

1. Open the site you use. In the browser menu (Alt+F), choose **Page actions → Add this site as an app** (ページの操作 → このサイトをアプリに追加). It needs a supported site manifest.
2. Open **Manage site apps** (サイトアプリを管理) in the same submenu. Check whether the entry was added and open it once to confirm it launches the right site. Remove it there if it no longer points where you want.
3. If the site can't be added or only needs a quick link, [bookmark it](bookmarks-history.md). A site entry doesn't grant offline mode, background sync, or push notifications; don't count on it when your connection drops.
