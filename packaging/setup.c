#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <commctrl.h>
#include <shellapi.h>
#include <shlwapi.h>
#include <strsafe.h>
#include <wchar.h>

#include "setup.h"

enum { INSTALL_TIMER = 1, ART_TIMER, SLIDE_TIMER, SLIDE_INTERVAL = 5500,
       SANDBOX_WARNING = 10, HERO_HEIGHT = 94 };

static BOOL use_japanese(void)
{
    return PRIMARYLANGID(GetUserDefaultUILanguage()) == LANG_JAPANESE;
}

#define LOCAL(ja, en) (use_japanese() ? (ja) : (en))

static const struct {
    const WCHAR *title, *body;
} slides[] = {
    { L"いつものページへ、すぐ戻れる",
      L"タブ検索で開いているページを見つけたり、閉じたタブを開き直したり。サイトごとのズームも覚えます。" },
    { L"独立系ブラウザ、Hayate",
      L"Hayate は独自の Rust 製エンジンを開発しています。ページの表示からブラウザの操作感まで、自分たちで作っています。" },
    { L"あなたの情報は、あなたのもの",
      L"Hayate は広告目的であなたの閲覧を追跡したり、個人情報を販売したりしません。閲覧履歴は端末内のプロファイルに保存します。" },
}, english_slides[] = {
    { L"Quickly return to your pages",
      L"Search open tabs or reopen closed ones. Hayate also remembers zoom levels for each site." },
    { L"Hayate, an independent browser",
      L"We build Hayate from the ground up, from our own Rust rendering engine to browser controls." },
    { L"Your data belongs to you",
      L"Hayate does not track your browsing for advertising or sell personal information. History stays in your local profile." },
};

typedef struct {
    WCHAR directory[MAX_PATH];
    HANDLE installer;
    HFONT headline;
    HFONT slide_heading;
    HBRUSH surface_brush;
    HBRUSH hero_brush;
    DWORD exit_code;
    BOOL installed;
    BOOL motion, high_contrast;
    BOOL slide_playing;
    unsigned slide;
    ULONGLONG art_started;
    COLORREF surface, hero, text, primary, on_primary, outline, error, warning;
} Setup;

static void refresh_art(HWND dialog, Setup *setup)
{
    setup->art_started = GetTickCount64();
    KillTimer(dialog, ART_TIMER);
    if (setup->motion && (setup->installer || setup->exit_code == 0))
        SetTimer(dialog, ART_TIMER, 32, NULL);
    InvalidateRect(GetDlgItem(dialog, IDC_ART), NULL, FALSE);
}

static void show_result(HWND dialog, const WCHAR *message)
{
    HWND status = GetDlgItem(dialog, IDC_STATUS);
    SetWindowTextW(status, message);
    NotifyWinEvent(EVENT_OBJECT_NAMECHANGE, status, OBJID_CLIENT, CHILDID_SELF);
}

static void show_slide(HWND dialog, const Setup *setup)
{
    WCHAR count[24];
    StringCchPrintfW(count, ARRAYSIZE(count), L"%u / %u", setup->slide + 1, (unsigned)ARRAYSIZE(slides));
    SetDlgItemTextW(dialog, IDC_SLIDE_TITLE, LOCAL(slides, english_slides)[setup->slide].title);
    SetDlgItemTextW(dialog, IDC_SLIDE_BODY, LOCAL(slides, english_slides)[setup->slide].body);
    SetDlgItemTextW(dialog, IDC_SLIDE_COUNT, count);
    InvalidateRect(GetDlgItem(dialog, IDC_SLIDE_ART), NULL, FALSE);
}

static void play_slides(HWND dialog, Setup *setup, BOOL play)
{
    KillTimer(dialog, SLIDE_TIMER);
    setup->slide_playing = play && (setup->installer || setup->installed)
        && SetTimer(dialog, SLIDE_TIMER, SLIDE_INTERVAL, NULL) != 0;
    SetDlgItemTextW(dialog, IDC_SLIDE_PLAY, setup->slide_playing ? LOCAL(L"一時停止", L"Pause") : LOCAL(L"再生", L"Play"));
}

static void step_slide(HWND dialog, Setup *setup, BOOL backwards)
{
    const unsigned count = ARRAYSIZE(slides);
    setup->slide = (setup->slide + (backwards ? count - 1 : 1)) % count;
    show_slide(dialog, setup);
}

static void show_slide_screen(HWND dialog, BOOL visible)
{
    const int controls[] = {
        IDC_SLIDE_TITLE, IDC_SLIDE_BODY, IDC_SLIDE_ART, IDC_SLIDE_COUNT,
        IDC_SLIDE_PREVIOUS, IDC_SLIDE_NEXT, IDC_SLIDE_PLAY,
    };
    for (unsigned i = 0; i < ARRAYSIZE(controls); ++i)
        ShowWindow(GetDlgItem(dialog, controls[i]), visible ? SW_SHOW : SW_HIDE);
    ShowWindow(GetDlgItem(dialog, IDC_DESTINATION_LABEL), visible ? SW_HIDE : SW_SHOW);
    ShowWindow(GetDlgItem(dialog, IDC_DESTINATION), visible ? SW_HIDE : SW_SHOW);
}

static void set_busy(HWND dialog, const Setup *setup, BOOL busy)
{
    HWND progress = GetDlgItem(dialog, IDC_PROGRESS);
    ShowWindow(progress, busy && setup->motion ? SW_SHOW : SW_HIDE);
    SendMessageW(progress, PBM_SETMARQUEE, busy && setup->motion, 24);
    EnableWindow(GetDlgItem(dialog, IDOK), !busy);
    EnableWindow(GetDlgItem(dialog, IDCANCEL), !busy);
    EnableWindow(GetDlgItem(dialog, IDC_DESTINATION), !busy);
    if (!busy)
        SetFocus(GetDlgItem(dialog, IDOK));
}

static HANDLE start_process(const WCHAR *executable, WCHAR *command, const WCHAR *directory)
{
    STARTUPINFOW startup = { .cb = sizeof(startup) };
    PROCESS_INFORMATION process;
    if (!CreateProcessW(executable, command, NULL, NULL, FALSE, 0, NULL, directory,
                        &startup, &process))
        return NULL;
    CloseHandle(process.hThread);
    return process.hProcess;
}

static void start_install(HWND dialog, Setup *setup)
{
    HWND destination = GetDlgItem(dialog, IDC_DESTINATION);
    WCHAR input[MAX_PATH], directory[MAX_PATH], source[MAX_PATH], payload[MAX_PATH];
    WCHAR command[2 * MAX_PATH + 24];
    GetWindowTextW(destination, input, ARRAYSIZE(input));
    DWORD length = GetFullPathNameW(input, ARRAYSIZE(directory), directory, NULL);
    const WCHAR *root = length && length < ARRAYSIZE(directory) ? PathSkipRootW(directory) : NULL;
    if (!PathSkipRootW(input) || wcspbrk(input, L"\"\r\n") || !root || !*root) {
        setup->exit_code = 2;
        show_result(dialog, LOCAL(L"インストール先には、ドライブ直下を除くフォルダーの絶対パスを指定してください。", L"Choose an absolute folder path other than a drive root."));
        SetFocus(destination);
        return;
    }
    PathRemoveBackslashW(directory);
    SetWindowTextW(destination, directory);

    length = GetModuleFileNameW(NULL, source, ARRAYSIZE(source));
    if (!length || length >= ARRAYSIZE(source) || !PathRemoveFileSpecW(source)
        || !PathCombineW(payload, source, L"HayatePayload.exe")
        // NSIS takes the remainder of the command line as the unquoted /D= value.
        || FAILED(StringCchPrintfW(command, ARRAYSIZE(command), L"\"%ls\" /S /D=%ls", payload, directory))
        || !SetTimer(dialog, INSTALL_TIMER, 100, NULL)) {
        setup->exit_code = 2;
        show_result(dialog, LOCAL(L"インストール処理を準備できませんでした。", L"Could not prepare installation."));
        return;
    }
    setup->installer = start_process(payload, command, source);
    if (!setup->installer) {
        KillTimer(dialog, INSTALL_TIMER);
        setup->exit_code = 2;
        show_result(dialog, LOCAL(L"インストール処理を起動できませんでした。", L"Could not start installation."));
        return;
    }
    StringCchCopyW(setup->directory, ARRAYSIZE(setup->directory), directory);
    setup->exit_code = 0;
    setup->slide = 0;
    SetDlgItemTextW(dialog, IDC_HEADING, LOCAL(L"インストール中", L"Installing"));
    SetDlgItemTextW(dialog, IDC_DESCRIPTION, LOCAL(L"インストールを待つ間に、Hayate の特徴をご紹介します。", L"Discover Hayate while you wait."));
    show_slide(dialog, setup);
    show_slide_screen(dialog, TRUE);
    set_busy(dialog, setup, TRUE);
    SetFocus(GetDlgItem(dialog, IDC_SLIDE_NEXT));
    play_slides(dialog, setup, setup->motion);
    refresh_art(dialog, setup);
    show_result(dialog, LOCAL(L"インストールしています…", L"Installing…"));
}

static void poll_install(HWND dialog, Setup *setup)
{
    if (!setup->installer)
        return;
    DWORD state = WaitForSingleObject(setup->installer, 0);
    if (state == WAIT_TIMEOUT)
        return;

    DWORD code;
    if (state != WAIT_OBJECT_0 || !GetExitCodeProcess(setup->installer, &code))
        code = 2;
    CloseHandle(setup->installer);
    setup->installer = NULL;
    KillTimer(dialog, INSTALL_TIMER);
    setup->exit_code = code;
    setup->installed = code == 0 || code == SANDBOX_WARNING;
    if (!setup->installed)
        play_slides(dialog, setup, FALSE);
    show_slide_screen(dialog, setup->installed);
    SetDlgItemTextW(dialog, IDC_HEADING, setup->installed ? LOCAL(L"準備完了！", L"Ready!") : L"Hayate Browser");
    SetDlgItemTextW(dialog, IDC_DESCRIPTION, setup->installed
        ? LOCAL(L"Hayate Browser を起動できます。", L"Hayate Browser is ready to launch.")
        : LOCAL(L"現在のユーザーにインストールします。管理者権限は不要です。", L"Installs for the current user. No administrator rights needed."));
    if (setup->installed)
        SetDlgItemTextW(dialog, IDOK, LOCAL(L"Hayate Browser を起動", L"Launch Hayate Browser"));
    set_busy(dialog, setup, FALSE);
    refresh_art(dialog, setup);
    if (setup->installed)
        EnableWindow(GetDlgItem(dialog, IDC_DESTINATION), FALSE);

    if (code == 0) {
        show_result(dialog, LOCAL(L"インストールが完了しました。", L"Installation complete."));
    } else if (code == SANDBOX_WARNING) {
        show_result(dialog, LOCAL(L"インストールは完了しました。Windows サンドボックスの確認に失敗しました。詳細はインストール先の css-sandbox-install.log にあります。", L"Installed, but the Windows sandbox check failed. See css-sandbox-install.log in the installation folder."));
    } else {
        WCHAR message[96];
        StringCchPrintfW(message, ARRAYSIZE(message), LOCAL(L"インストールに失敗しました (終了コード %lu)。", L"Installation failed (exit code %lu)."), code);
        show_result(dialog, message);
    }
}

static void launch_browser(HWND dialog, Setup *setup)
{
    WCHAR bin[MAX_PATH], executable[MAX_PATH], command[MAX_PATH + 4];
    if (PathCombineW(bin, setup->directory, L"bin")
        && PathCombineW(executable, bin, L"hayate.exe")
        && SUCCEEDED(StringCchPrintfW(command, ARRAYSIZE(command), L"\"%ls\"", executable))) {
        HANDLE process = start_process(executable, command, bin);
        if (process) {
            CloseHandle(process);
            EndDialog(dialog, setup->exit_code);
            return;
        }
    }
    show_result(dialog, LOCAL(L"Hayate Browser を起動できませんでした。", L"Could not launch Hayate Browser."));
}

static POINT art_point(int width, int height, int x, int y)
{
    return (POINT){ MulDiv(x, width, 132), MulDiv(y, height, 84) };
}

static void round_shape(HDC dc, int width, int height, int x, int y,
                        int w, int h, int radius, COLORREF color)
{
    POINT start = art_point(width, height, x, y);
    POINT end = art_point(width, height, x + w, y + h);
    POINT corners = art_point(width, height, radius, radius);
    SetDCBrushColor(dc, color);
    RoundRect(dc, start.x, start.y, end.x, end.y, corners.x, corners.y);
}

static void sparkle(HDC dc, int width, int height, int x, int y, int size, COLORREF color)
{
    int tip = size * 3 / 10;
    POINT points[] = {
        art_point(width, height, x, y - size),
        art_point(width, height, x + tip, y - tip),
        art_point(width, height, x + size, y),
        art_point(width, height, x + tip, y + tip),
        art_point(width, height, x, y + size),
        art_point(width, height, x - tip, y + tip),
        art_point(width, height, x - size, y),
        art_point(width, height, x - tip, y - tip),
    };
    SetDCBrushColor(dc, color);
    Polygon(dc, points, ARRAYSIZE(points));
}

static int bounce(ULONGLONG elapsed, int period, int height)
{
    int step = (int)(elapsed % period);
    int distance = step < period / 2 ? step : period - step;
    return height * distance / (period / 2);
}

static void paint_art(HDC dc, const RECT *area, const Setup *setup)
{
    FillRect(dc, area, setup->hero_brush);
    if (setup->high_contrast)
        return;
    int width = area->right, height = area->bottom;
    int saved = SaveDC(dc);
    if (!saved)
        return;
    SelectObject(dc, GetStockObject(DC_BRUSH));
    SelectObject(dc, GetStockObject(NULL_PEN));
    ULONGLONG elapsed = setup->motion ? GetTickCount64() - setup->art_started : 0;
    BOOL complete = setup->installed && setup->exit_code == 0;
    if (!setup->installer && elapsed >= (complete ? 1050 : 3000))
        elapsed = 0;
    const COLORREF mint = RGB(74, 218, 176), coral = RGB(248, 101, 145);
    const COLORREF mango = RGB(255, 190, 65), sky = RGB(132, 174, 255);
    round_shape(dc, width, height, 7, 41 + bounce(elapsed, 1650, 5), 37, 34, 23, mint);
    round_shape(dc, width, height, 94, 15 - bounce(elapsed, 1600, 5), 25, 25, 20, coral);
    round_shape(dc, width, height, 102, 57, 20, 7, 7, sky);
    sparkle(dc, width, height, 24, 21 - bounce(elapsed, 1400, 4), 10, mango);
    sparkle(dc, width, height, 114, 48 + bounce(elapsed, 1350, 6), 9, setup->primary);
    if (complete) {
        round_shape(dc, width, height, 41, 18, 55, 55, 55, RGB(0, 115, 93));
        POINT stroke[] = {
            art_point(width, height, 54, 46), art_point(width, height, 64, 55),
            art_point(width, height, 83, 35),
        };
        HPEN pen = CreatePen(PS_SOLID, MulDiv(5, height, 84), RGB(255, 255, 255));
        if (pen) {
            HGDIOBJ previous = SelectObject(dc, pen);
            Polyline(dc, stroke, ARRAYSIZE(stroke));
            SelectObject(dc, previous);
            DeleteObject(pen);
        }
        if (elapsed) {
            int spread = (int)(elapsed * 24 / 1050);
            sparkle(dc, width, height, 44 - spread, 30 - spread / 2, 5, coral);
            sparkle(dc, width, height, 82 + spread, 25 - spread / 2, 5, mango);
            round_shape(dc, width, height, 84 + spread, 53 + spread / 2, 5, 5, 5, sky);
        }
    } else {
        int rise = bounce(elapsed, 1800, 5);
        round_shape(dc, width, height, 38, 26 - rise, 66, 47, 16, RGB(199, 166, 255));
        round_shape(dc, width, height, 33, 20 - rise, 66, 46, 15, setup->primary);
        round_shape(dc, width, height, 36, 33 - rise, 60, 30, 9, RGB(255, 255, 255));
        round_shape(dc, width, height, 41, 25 - rise, 4, 4, 4, mango);
        round_shape(dc, width, height, 48, 25 - rise, 4, 4, 4, coral);
        round_shape(dc, width, height, 55, 25 - rise, 4, 4, 4, mint);
        if (setup->installer) {
            round_shape(dc, width, height, 46, 46 - rise, 40, 8, 8, setup->hero);
            round_shape(dc, width, height, 46 + bounce(elapsed, 1250, 27),
                        46 - rise, 13, 8, 8, setup->primary);
        } else {
            sparkle(dc, width, height, 66, 48 - rise, 11, setup->primary);
        }
    }
    RestoreDC(dc, saved);
}

static void paint_slide_art(HDC dc, const RECT *area, const Setup *setup)
{
    FillRect(dc, area, setup->surface_brush);
    int width = area->right, height = area->bottom;
    int saved = SaveDC(dc);
    if (!saved)
        return;
    SelectObject(dc, GetStockObject(DC_BRUSH));
    SelectObject(dc, GetStockObject(NULL_PEN));
    COLORREF ink = setup->text, paper = RGB(255, 255, 255);
    COLORREF sky = RGB(210, 236, 255), mint = RGB(183, 248, 217), peach = RGB(255, 225, 203);
    COLORREF blue = RGB(51, 93, 191), purple = setup->primary, green = RGB(2, 115, 94);
    if (setup->high_contrast) {
        paper = sky = mint = peach = setup->surface;
        blue = purple = green = ink;
    }

    switch (setup->slide) {
    case 0: {
        round_shape(dc, width, height, 0, 0, 132, 84, 14, sky);
        round_shape(dc, width, height, 20, 16, 67, 42, 9, blue);
        round_shape(dc, width, height, 23, 24, 61, 30, 5, sky);
        round_shape(dc, width, height, 35, 25, 68, 43, 8, purple);
        round_shape(dc, width, height, 38, 34, 62, 31, 5, paper);
        round_shape(dc, width, height, 46, 42, 26, 4, 4, blue);
        round_shape(dc, width, height, 46, 52, 16, 4, 4, blue);
        POINT handle[] = {
            art_point(width, height, 90, 55), art_point(width, height, 109, 68),
            art_point(width, height, 105, 73), art_point(width, height, 86, 60),
        };
        SetDCBrushColor(dc, ink);
        Polygon(dc, handle, ARRAYSIZE(handle));
        round_shape(dc, width, height, 74, 40, 24, 24, 24, ink);
        round_shape(dc, width, height, 79, 45, 14, 14, 14, paper);
        sparkle(dc, width, height, 107, 22, 8, blue);
        break;
    }
    case 1: {
        round_shape(dc, width, height, 0, 0, 132, 84, 14, peach);
        round_shape(dc, width, height, 22, 17, 89, 52, 13, purple);
        round_shape(dc, width, height, 25, 28, 83, 37, 7, paper);
        round_shape(dc, width, height, 31, 21, 4, 4, 4, peach);
        round_shape(dc, width, height, 39, 21, 4, 4, 4, mint);
        POINT marks[][3] = {
            { art_point(width, height, 53, 38), art_point(width, height, 43, 47),
              art_point(width, height, 53, 55) },
            { art_point(width, height, 71, 37), art_point(width, height, 62, 56) },
            { art_point(width, height, 80, 38), art_point(width, height, 90, 47),
              art_point(width, height, 80, 55) },
        };
        HPEN pen = CreatePen(PS_SOLID, MulDiv(3, height, 84), purple);
        if (pen) {
            HGDIOBJ previous = SelectObject(dc, pen);
            Polyline(dc, marks[0], 3);
            Polyline(dc, marks[1], 2);
            Polyline(dc, marks[2], 3);
            SelectObject(dc, previous);
            DeleteObject(pen);
        }
        sparkle(dc, width, height, 111, 68, 9, purple);
        break;
    }
    case 2: {
        round_shape(dc, width, height, 0, 0, 132, 84, 14, mint);
        POINT shield[] = {
            art_point(width, height, 66, 12), art_point(width, height, 94, 22),
            art_point(width, height, 91, 49), art_point(width, height, 81, 63),
            art_point(width, height, 66, 74), art_point(width, height, 51, 63),
            art_point(width, height, 41, 49), art_point(width, height, 38, 22),
        };
        SetDCBrushColor(dc, green);
        Polygon(dc, shield, ARRAYSIZE(shield));
        round_shape(dc, width, height, 56, 29, 20, 22, 18, paper);
        round_shape(dc, width, height, 60, 33, 12, 16, 12, green);
        round_shape(dc, width, height, 53, 42, 26, 17, 5, paper);
        round_shape(dc, width, height, 64, 48, 4, 6, 4, green);
        sparkle(dc, width, height, 28, 51, 8, green);
        sparkle(dc, width, height, 104, 28, 10, green);
        break;
    }
    }
    RestoreDC(dc, saved);
}

static void draw_art(const Setup *setup, const DRAWITEMSTRUCT *item)
{
    RECT area = item->rcItem;
    void (*paint)(HDC, const RECT *, const Setup *) =
        item->CtlID == IDC_SLIDE_ART ? paint_slide_art : paint_art;
    HDC buffer = CreateCompatibleDC(item->hDC);
    HBITMAP bitmap = buffer ? CreateCompatibleBitmap(item->hDC, area.right, area.bottom) : NULL;
    if (bitmap) {
        HGDIOBJ previous = SelectObject(buffer, bitmap);
        paint(buffer, &area, setup);
        BitBlt(item->hDC, 0, 0, area.right, area.bottom, buffer, 0, 0, SRCCOPY);
        SelectObject(buffer, previous);
        DeleteObject(bitmap);
    } else {
        paint(item->hDC, &area, setup);
    }
    if (buffer)
        DeleteDC(buffer);
}

static void draw_button(HWND dialog, const Setup *setup, const DRAWITEMSTRUCT *item)
{
    BOOL primary = item->CtlID == IDOK;
    BOOL enabled = !(item->itemState & ODS_DISABLED);
    COLORREF fill = primary && enabled ? setup->primary : setup->surface;
    COLORREF ink = !enabled ? setup->outline : primary ? setup->on_primary : setup->text;
    RECT rect = item->rcItem;
    FillRect(item->hDC, &rect, setup->surface_brush);
    InflateRect(&rect, -1, -1);
    HBRUSH brush = CreateSolidBrush(fill);
    HPEN pen = CreatePen(PS_SOLID, 1, primary && enabled ? setup->primary : setup->outline);
    HGDIOBJ previous_brush = SelectObject(item->hDC, brush);
    HGDIOBJ previous_pen = SelectObject(item->hDC, pen);
    int diameter = rect.bottom - rect.top;
    RoundRect(item->hDC, rect.left, rect.top, rect.right, rect.bottom, diameter, diameter);
    SelectObject(item->hDC, previous_brush);
    SelectObject(item->hDC, previous_pen);
    DeleteObject(brush);
    DeleteObject(pen);
    if (item->itemState & ODS_SELECTED)
        OffsetRect(&rect, 0, 1);
    if ((item->itemState & (ODS_FOCUS | ODS_NOFOCUSRECT)) == ODS_FOCUS) {
        RECT focus = rect;
        InflateRect(&focus, -7, -4);
        DrawFocusRect(item->hDC, &focus);
    }
    WCHAR label[64];
    GetDlgItemTextW(dialog, item->CtlID, label, ARRAYSIZE(label));
    SetBkMode(item->hDC, TRANSPARENT);
    SetTextColor(item->hDC, ink);
    DrawTextW(item->hDC, label, -1, &rect, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
}

static void init_dialog(HWND dialog, Setup *setup)
{
    HINSTANCE instance = (HINSTANCE)GetWindowLongPtrW(dialog, GWLP_HINSTANCE);
    HICON icon = LoadIconW(instance, MAKEINTRESOURCEW(IDI_KAZE));
    SendMessageW(dialog, WM_SETICON, ICON_BIG, (LPARAM)icon);
    SendMessageW(dialog, WM_SETICON, ICON_SMALL, (LPARAM)icon);
    HIGHCONTRASTW contrast = { .cbSize = sizeof(contrast) };
    if (SystemParametersInfoW(SPI_GETHIGHCONTRAST, sizeof(contrast), &contrast, 0)
        && (contrast.dwFlags & HCF_HIGHCONTRASTON)) {
        setup->high_contrast = TRUE;
        setup->surface = GetSysColor(COLOR_WINDOW);
        setup->hero = setup->surface;
        setup->text = GetSysColor(COLOR_WINDOWTEXT);
        setup->primary = GetSysColor(COLOR_HIGHLIGHT);
        setup->on_primary = GetSysColor(COLOR_HIGHLIGHTTEXT);
        setup->outline = GetSysColor(COLOR_GRAYTEXT);
        setup->error = setup->text;
        setup->warning = setup->text;
    }
    if (!setup->high_contrast)
        SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, &setup->motion, 0);
    setup->surface_brush = CreateSolidBrush(setup->surface);
    setup->hero_brush = CreateSolidBrush(setup->hero);
    LOGFONTW font;
    HFONT normal = (HFONT)SendMessageW(dialog, WM_GETFONT, 0, 0);
    if (GetObjectW(normal, sizeof(font), &font)) {
        font.lfHeight = font.lfHeight * 5 / 2;
        font.lfWeight = FW_SEMIBOLD;
        setup->headline = CreateFontIndirectW(&font);
        if (setup->headline)
            SendDlgItemMessageW(dialog, IDC_HEADING, WM_SETFONT, (WPARAM)setup->headline, TRUE);
        font.lfHeight = font.lfHeight * 3 / 5;
        setup->slide_heading = CreateFontIndirectW(&font);
        if (setup->slide_heading)
            SendDlgItemMessageW(dialog, IDC_SLIDE_TITLE, WM_SETFONT, (WPARAM)setup->slide_heading, TRUE);
    }
    SendDlgItemMessageW(dialog, IDC_DESTINATION, EM_SETLIMITTEXT, MAX_PATH - 1, 0);
    SetDlgItemTextW(dialog, IDC_DESTINATION, setup->directory);
    ShowWindow(GetDlgItem(dialog, IDC_PROGRESS), SW_HIDE);
    show_slide_screen(dialog, FALSE);
    refresh_art(dialog, setup);
}

static INT_PTR CALLBACK dialog_proc(HWND dialog, UINT message, WPARAM wparam, LPARAM lparam)
{
    Setup *setup = (Setup *)GetWindowLongPtrW(dialog, DWLP_USER);
    if (message == WM_INITDIALOG) {
        setup = (Setup *)lparam;
        SetWindowLongPtrW(dialog, DWLP_USER, (LONG_PTR)setup);
        if (!use_japanese()) {
            SetWindowTextW(dialog, L"Hayate Browser Setup");
            SetDlgItemTextW(dialog, IDC_DESCRIPTION, L"Installs for the current user. No administrator rights needed.");
            SetDlgItemTextW(dialog, IDC_DESTINATION_LABEL, L"&Destination");
            SetDlgItemTextW(dialog, IDC_SLIDE_PLAY, L"Pause");
            SetDlgItemTextW(dialog, IDC_SLIDE_PREVIOUS, L"Back");
            SetDlgItemTextW(dialog, IDC_SLIDE_NEXT, L"Next");
            SetDlgItemTextW(dialog, IDCANCEL, L"Close");
            SetDlgItemTextW(dialog, IDOK, L"Install");
        }
        init_dialog(dialog, setup);
        return TRUE;
    }
    if (!setup)
        return FALSE;
    switch (message) {
    case WM_COMMAND:
        if (LOWORD(wparam) == IDC_SLIDE_PREVIOUS || LOWORD(wparam) == IDC_SLIDE_NEXT) {
            if (setup->installer || setup->installed) {
                step_slide(dialog, setup, LOWORD(wparam) == IDC_SLIDE_PREVIOUS);
                if (setup->slide_playing)
                    play_slides(dialog, setup, TRUE);
            }
            return TRUE;
        }
        if (LOWORD(wparam) == IDC_SLIDE_PLAY) {
            play_slides(dialog, setup, !setup->slide_playing);
            return TRUE;
        }
        if (LOWORD(wparam) == IDCANCEL) {
            if (!setup->installer)
                EndDialog(dialog, setup->exit_code);
            return TRUE;
        }
        if (LOWORD(wparam) == IDOK) {
            if (!setup->installer) {
                if (setup->installed)
                    launch_browser(dialog, setup);
                else
                    start_install(dialog, setup);
            }
            return TRUE;
        }
        break;
    case WM_CLOSE:
        if (!setup->installer)
            EndDialog(dialog, setup->exit_code);
        return TRUE;
    case WM_TIMER:
        if (wparam == INSTALL_TIMER)
            poll_install(dialog, setup);
        if (wparam == SLIDE_TIMER && setup->slide_playing)
            step_slide(dialog, setup, FALSE);
        if (wparam == ART_TIMER) {
            ULONGLONG elapsed = GetTickCount64() - setup->art_started;
            if (!setup->installer && elapsed >= (setup->installed ? 1050 : 3000))
                KillTimer(dialog, ART_TIMER);
            if (!IsIconic(dialog))
                InvalidateRect(GetDlgItem(dialog, IDC_ART), NULL, FALSE);
        }
        return TRUE;
    case WM_DRAWITEM: {
        const DRAWITEMSTRUCT *item = (const DRAWITEMSTRUCT *)lparam;
        if (item->CtlID == IDC_ART || item->CtlID == IDC_SLIDE_ART) {
            draw_art(setup, item);
            return TRUE;
        }
        if (item->CtlType == ODT_BUTTON) {
            draw_button(dialog, setup, item);
            return TRUE;
        }
        break;
    }
    case WM_ERASEBKGND: {
        HDC dc = (HDC)wparam;
        RECT frame, hero = { 0, 0, 0, HERO_HEIGHT };
        GetClientRect(dialog, &frame);
        MapDialogRect(dialog, &hero);
        hero.right = frame.right;
        FillRect(dc, &frame, setup->surface_brush);
        FillRect(dc, &hero, setup->hero_brush);
        return TRUE;
    }
    case WM_CTLCOLORDLG:
        return (INT_PTR)setup->surface_brush;
    case WM_CTLCOLORSTATIC: {
        HDC dc = (HDC)wparam;
        int control = GetDlgCtrlID((HWND)lparam);
        COLORREF ink = setup->text;
        if (control == IDC_STATUS && setup->exit_code)
            ink = setup->exit_code == SANDBOX_WARNING ? setup->warning : setup->error;
        SetTextColor(dc, ink);
        SetBkMode(dc, TRANSPARENT);
        if (control == IDC_HEADING || control == IDC_DESCRIPTION)
            return (INT_PTR)setup->hero_brush;
        return (INT_PTR)setup->surface_brush;
    }
    }
    return FALSE;
}

int WINAPI wWinMain(HINSTANCE instance, HINSTANCE previous, PWSTR command, int show)
{
    (void)previous;
    (void)command;
    (void)show;
    INITCOMMONCONTROLSEX controls = { sizeof(controls), ICC_PROGRESS_CLASS };
    InitCommonControlsEx(&controls);
    Setup setup = {
        .surface = RGB(255, 250, 255), .hero = RGB(239, 225, 255),
        .text = RGB(39, 25, 63), .primary = RGB(104, 45, 190),
        .on_primary = RGB(255, 255, 255), .outline = RGB(114, 88, 136),
        .error = RGB(166, 30, 43), .warning = RGB(126, 69, 15),
    };
    int count;
    WCHAR **arguments = CommandLineToArgvW(GetCommandLineW(), &count);
    DWORD length = arguments && count == 2
        ? GetFullPathNameW(arguments[1], ARRAYSIZE(setup.directory), setup.directory, NULL)
        : 0;
    if (arguments)
        LocalFree(arguments);
    if (!length || length >= ARRAYSIZE(setup.directory)) {
        MessageBoxW(NULL, LOCAL(L"配布用の Hayate Browser インストーラーから起動してください。", L"Launch from the Hayate Browser installer."),
                    LOCAL(L"Hayate Browser セットアップ", L"Hayate Browser Setup"), MB_OK | MB_ICONERROR);
        return 2;
    }
    INT_PTR result = DialogBoxParamW(instance, MAKEINTRESOURCEW(IDD_SETUP), NULL, dialog_proc, (LPARAM)&setup);
    if (setup.headline)
        DeleteObject(setup.headline);
    if (setup.slide_heading)
        DeleteObject(setup.slide_heading);
    if (setup.surface_brush)
        DeleteObject(setup.surface_brush);
    if (setup.hero_brush)
        DeleteObject(setup.hero_brush);
    return result == -1 ? 2 : (int)result;
}
