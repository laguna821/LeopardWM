// SPDX-License-Identifier: GPL-3.0-only
// Optional local test fixture. Only our six ordinary Win32 windows receive
// WM_KEYDOWN. The fixture only counts Enter presses. No global keyboard hooks.
#define _UNICODE
#define WIN32_LEAN_AND_MEAN
#define _WIN32_WINNT 0x0A00
#include <windows.h>
#include <dwmapi.h>
#include <wchar.h>
#include <stdio.h>

typedef struct {
    HMONITOR id;
    RECT bounds, work;
} Screen;
typedef struct {
    int index;
    unsigned int hits;
    HMONITOR display;
    LONG last_top;
} Card;
static Screen screens[2];
static int count, open_cards;
static Card cards[6];
static HANDLE launch;
static const wchar_t caption[] = L"LeopardWM · 상하 모니터 테스트 v2";

static BOOL CALLBACK add_screen(HMONITOR monitor, HDC dc, LPRECT area, LPARAM context) {
    (void)dc;
    (void)area;
    (void)context;
    if (++count > 2)
        return FALSE;
    MONITORINFO info = {0};
    info.cbSize = sizeof(info);
    if (!GetMonitorInfoW(monitor, &info))
        return FALSE;
    screens[count - 1] = (Screen){monitor, info.rcMonitor, info.rcWork};
    return TRUE;
}

static BOOL identify_pair(void) {
    count = 0;
    if (!EnumDisplayMonitors(NULL, NULL, add_screen, 0) || count != 2)
        return FALSE;
    if (screens[0].bounds.top > screens[1].bounds.top) {
        Screen saved = screens[0];
        screens[0] = screens[1];
        screens[1] = saved;
    }
    RECT a = screens[0].bounds, b = screens[1].bounds;
    return a.bottom <= b.top && a.left < b.right && b.left < a.right;
}

static void line(HDC dc, RECT area, int y, int px, COLORREF color, int weight, const wchar_t *text) {
    HFONT f =
        CreateFontW(-px, 0, 0, 0, weight, FALSE, FALSE, FALSE, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS,
                    CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY, DEFAULT_PITCH, L"Malgun Gothic");
    HGDIOBJ old = SelectObject(dc, f);
    SetTextColor(dc, color);
    area.top = y - px;
    area.bottom = y + px;
    DrawTextW(dc, text, -1, &area,
              DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX);
    SelectObject(dc, old);
    DeleteObject(f);
}

static void draw_card(HWND hwnd, Card *card) {
    PAINTSTRUCT ps;
    HDC screen = BeginPaint(hwnd, &ps);
    RECT box;
    GetClientRect(hwnd, &box);
    int w = box.right, h = box.bottom;
    if (w <= 0 || h <= 0) {
        EndPaint(hwnd, &ps);
        return;
    }
    HDC dc = CreateCompatibleDC(screen);
    HBITMAP image = CreateCompatibleBitmap(screen, w, h);
    HGDIOBJ old = SelectObject(dc, image);
    BOOL first = card->index < 3;
    card->display = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
    BOOL lower = card->display == screens[1].id;
    BOOL active = GetForegroundWindow() == hwnd;
    COLORREF ink = RGB(243, 247, 252), accent = first ? RGB(108, 232, 207) : RGB(190, 181, 255);
    HBRUSH base = CreateSolidBrush(first ? RGB(14, 50, 54) : RGB(38, 33, 78));
    FillRect(dc, &box, base);
    DeleteObject(base);
    if (active) {
        HBRUSH border = CreateSolidBrush(ink);
        for (int i = 0; i < 8; i++) {
            RECT inset = {i, i, w - i, h - i};
            FrameRect(dc, &inset, border);
        }
        DeleteObject(border);
    }
    int unit = max(9, min(34, min(w / 26, h / 20)));
    SetBkMode(dc, TRANSPARENT);
    wchar_t label[96];
    swprintf(label, 96, L"%lc%d", first ? L'A' : L'B', card->index % 3 + 1);
    line(dc, box, h / 6, unit, accent, 700, first ? L"처음 위치  ·  위쪽" : L"처음 위치  ·  아래쪽");
    line(dc, box, h * 33 / 100, unit * 4, ink, 800, label);
    line(dc, box, h * 48 / 100, unit * 5 / 4, accent, 700,
         lower ? L"현재 아래 모니터" : L"현재 위 모니터");
    // Show actual visible bounds, excluding the invisible Win32 resize borders.
    RECT frame;
    MONITORINFO monitor = {0};
    monitor.cbSize = sizeof(monitor);
    if (GetMonitorInfoW(card->display, &monitor) &&
        SUCCEEDED(DwmGetWindowAttribute(hwnd, DWMWA_EXTENDED_FRAME_BOUNDS, &frame, sizeof(frame)))) {
        RECT work = monitor.rcWork;
        int percent = MulDiv(frame.right - frame.left, 100, max(1, work.right - work.left));
        swprintf(label, 96, L"너비 %d%%   ·   위 %ld px   ·   아래 %ld px%ls", percent,
                 frame.top - work.top, work.bottom - frame.bottom,
                 IsZoomed(hwnd) ? L"   ·   Windows 최대화 중" : L"");
        line(dc, box, h * 56 / 100, unit * 3 / 4, accent, 400, label);
    }
    if (active) {
        swprintf(label, 96, L"키보드 입력 중   ·   Enter %u회", card->hits);
    } else {
        swprintf(label, 96, L"대기 중   ·   Enter %u회", card->hits);
    }
    line(dc, box, h * 66 / 100, unit, active ? ink : accent, active ? 700 : 400, label);
    line(dc, box, h * 76 / 100, unit * 3 / 4, ink, 400,
         L"제목 표시줄 더블클릭 또는 Ctrl + Alt + M   너비 전환");
    line(dc, box, h * 83 / 100, unit * 3 / 4, ink, 400,
         L"Win + ← →   연속 이동      Win + ↑ ↓   위아래 교환");
    line(dc, box, h * 90 / 100, unit * 3 / 4, ink, 400,
         L"Enter   입력 확인      Esc   테스트 창 모두 닫기");
    BitBlt(screen, 0, 0, w, h, dc, 0, 0, SRCCOPY);
    SelectObject(dc, old);
    DeleteObject(image);
    DeleteDC(dc);
    EndPaint(hwnd, &ps);
}

static LRESULT CALLBACK card_proc(HWND hwnd, UINT msg, WPARAM key, LPARAM param) {
    Card *card = (Card *)GetWindowLongPtrW(hwnd, GWLP_USERDATA);
    if (msg == WM_CREATE) {
        card = (Card *)((CREATESTRUCTW *)param)->lpCreateParams;
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, (LONG_PTR)card);
        open_cards++;
    }
    if (card)
        switch (msg) {
        case WM_KEYDOWN:
            if (key == VK_ESCAPE) {
                PostQuitMessage(0);
                return 0;
            }
            if (key == VK_RETURN && !(param & (1L << 30))) {
                card->hits++;
                InvalidateRect(hwnd, NULL, FALSE);
                return 0;
            }
            break;
        case WM_ERASEBKGND:
            return 1;
        case WM_PAINT:
            draw_card(hwnd, card);
            return 0;
        case WM_ACTIVATE:
        case WM_SETFOCUS:
        case WM_KILLFOCUS:
        case WM_SIZE:
            InvalidateRect(hwnd, NULL, FALSE);
            break;
        case WM_MOVE: {
            LONG top = (short)HIWORD(param);
            if (card->last_top != top || card->display != MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST)) {
                card->last_top = top;
                InvalidateRect(hwnd, NULL, FALSE);
            }
            break;
        }
        case WM_DESTROY:
            if (--open_cards == 0)
                PostQuitMessage(0);
            return 0;
        }
    return DefWindowProcW(hwnd, msg, key, param);
}

static int fail(const wchar_t *text) {
    MessageBoxW(NULL, text, caption, MB_OK | MB_ICONWARNING);
    return 1;
}

int WINAPI wWinMain(HINSTANCE instance, HINSTANCE prior, PWSTR arguments, int show) {
    (void)prior;
    (void)arguments;
    (void)show;
    SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    wchar_t path[32768];
    DWORD length = GetModuleFileNameW(NULL, path, 32768);
    if (!length || length >= 32768 || !wcsrchr(path, L'\\'))
        return 1;
    *wcsrchr(path, L'\\') = 0;
    if (!SetCurrentDirectoryW(path))
        return fail(L"테스트 파일이 있는 폴더를 열지 못했습니다.");
    const wchar_t *required[] = {L"stacked-lab.toml", L"lwm.exe", L"leopardwm.exe",
                                 L"leopardwm-watchdog.exe"};
    for (size_t i = 0; i < sizeof(required) / sizeof(*required); i++) {
        if (GetFileAttributesW(required[i]) == INVALID_FILE_ATTRIBUTES)
            return fail(L"압축 파일 전체를 한 폴더에 풀어 주세요.");
    }
    if (FindWindowW(L"StackedLabTestCard", NULL))
        return fail(
            L"테스트 창이 이미 열려 있습니다. 기존 테스트 창을 클릭한 뒤 Esc를 누르면 모두 닫힙니다.");
    if (!identify_pair())
        return fail(
            L"Windows 디스플레이 설정에서 모니터 두 대를 확장하고 위아래로 배치한 뒤 다시 실행하세요.");
    if (MessageBoxW(NULL,
                    L"Smooth는 켜 두고 이미 실행 중인 LeopardWM은 종료해 주세요.\n\n위쪽에 A 창 세 개, "
                    L"아래쪽에 B 창 세 개를 연 뒤 LeopardWM을 시작합니다. 열려 있는 다른 앱의 위치도 "
                    L"바뀔 수 있습니다.\n\n테스트 창은 Esc로 닫고, LeopardWM은 Stop-Lab.cmd로 종료할 "
                    L"수 있습니다.\n\n시작할까요?",
                    caption, MB_OKCANCEL | MB_ICONINFORMATION) != IDOK)
        return 0;

    WNDCLASSW cls = {0};
    cls.hInstance = instance;
    cls.lpfnWndProc = card_proc;
    cls.lpszClassName = L"StackedLabTestCard";
    cls.hCursor = LoadCursorW(NULL, IDC_ARROW);
    cls.hIcon = LoadIconW(NULL, IDI_APPLICATION);
    if (!RegisterClassW(&cls))
        return 1;
    for (int i = 0; i < 6; i++) {
        RECT a = screens[i / 3].work;
        int slot = (a.right - a.left) / 3;
        int h = a.bottom - a.top;
        wchar_t name[64];
        swprintf(name, 64, L"%lc%d  |  상하 모니터 테스트 v2", i < 3 ? L'A' : L'B', i % 3 + 1);
        cards[i].index = i;
        HWND hwnd = CreateWindowExW(0, cls.lpszClassName, name, WS_OVERLAPPEDWINDOW,
                                    a.left + (i % 3) * slot + 10, a.top + h / 10, slot - 20, h * 8 / 10,
                                    NULL, NULL, instance, &cards[i]);
        if (!hwnd)
            return fail(L"테스트 창을 만들 수 없습니다.");
        ShowWindow(hwnd, i == 5 ? SW_SHOW : SW_SHOWNOACTIVATE);
        UpdateWindow(hwnd);
    }
    STARTUPINFOW si = {0};
    PROCESS_INFORMATION pi = {0};
    si.cb = sizeof(si);
    wchar_t command[] = L"lwm.exe run --wait-ms 15000";
    if (!CreateProcessW(L".\\lwm.exe", command, NULL, NULL, FALSE, CREATE_NO_WINDOW, NULL, NULL, &si,
                        &pi))
        return fail(L"lwm.exe를 시작하지 못했습니다. Start-Lab.cmd에서 오류를 확인하세요.");
    CloseHandle(pi.hThread);
    launch = pi.hProcess;
    UINT_PTR timer = SetTimer(NULL, 0, 200, NULL);
    MSG msg;
    while (GetMessageW(&msg, NULL, 0, 0) > 0) {
        if (msg.message == WM_TIMER && msg.hwnd == NULL && msg.wParam == timer && launch &&
            WaitForSingleObject(launch, 0) == WAIT_OBJECT_0) {
            DWORD code = 1;
            GetExitCodeProcess(launch, &code);
            CloseHandle(launch);
            launch = NULL;
            KillTimer(NULL, timer);
            if (code != 0)
                fail(L"LeopardWM이 시작을 확인하지 못했습니다. Esc로 테스트 창을 닫은 뒤 "
                     L"Start-Lab.cmd의 메시지를 확인하세요.");
        }
        TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }
    if (launch)
        CloseHandle(launch);
    return 0;
}
