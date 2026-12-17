#include "win32_window.h"

#include <algorithm>
#include <dwmapi.h>
#include <flutter_windows.h>

#include "resource.h"
#include "window_ipc.h"

namespace {

/// Window attribute that enables dark mode window decorations.
///
/// Redefined in case the developer's machine has a Windows SDK older than
/// version 10.0.22000.0.
/// See: https://docs.microsoft.com/windows/win32/api/dwmapi/ne-dwmapi-dwmwindowattribute
#ifndef DWMWA_USE_IMMERSIVE_DARK_MODE
#define DWMWA_USE_IMMERSIVE_DARK_MODE 20
#endif

constexpr const wchar_t* kWindowClassName = kDawalWindowClassName;

constexpr const wchar_t kWindowStateRegKey[] =
    L"Software\\EurekaDigital\\DawalPDF\\WindowState";
constexpr LONG kMinWindowWidth = 640;
constexpr LONG kMinWindowHeight = 480;
constexpr LONG kMaxWindowExtent = 16000;

bool ReadRegDword(HKEY key, const wchar_t* name, DWORD* out_value) {
  DWORD size = sizeof(DWORD);
  LSTATUS status = RegGetValueW(key, nullptr, name, RRF_RT_REG_DWORD, nullptr,
                                out_value, &size);
  return status == ERROR_SUCCESS;
}

bool LoadSavedWindowState(RECT* out_workspace_rect, bool* out_maximized) {
  HKEY key = nullptr;
  if (RegOpenKeyExW(HKEY_CURRENT_USER, kWindowStateRegKey, 0, KEY_READ, &key) !=
      ERROR_SUCCESS) {
    return false;
  }

  DWORD valid = 0;
  DWORD left = 0;
  DWORD top = 0;
  DWORD right = 0;
  DWORD bottom = 0;
  DWORD maximized = 0;

  bool ok = ReadRegDword(key, L"Valid", &valid) && valid == 1 &&
            ReadRegDword(key, L"Left", &left) &&
            ReadRegDword(key, L"Top", &top) &&
            ReadRegDword(key, L"Right", &right) &&
            ReadRegDword(key, L"Bottom", &bottom) &&
            ReadRegDword(key, L"Maximized", &maximized);
  RegCloseKey(key);

  if (!ok) {
    return false;
  }

  RECT r;
  r.left = static_cast<LONG>(left);
  r.top = static_cast<LONG>(top);
  r.right = static_cast<LONG>(right);
  r.bottom = static_cast<LONG>(bottom);

  const LONG width = r.right - r.left;
  const LONG height = r.bottom - r.top;
  if (width < kMinWindowWidth || height < kMinWindowHeight ||
      width > kMaxWindowExtent || height > kMaxWindowExtent) {
    return false;
  }

  *out_workspace_rect = r;
  *out_maximized = (maximized != 0);
  return true;
}

void WriteRegDword(HKEY key, const wchar_t* name, DWORD value) {
  RegSetValueExW(key, name, 0, REG_DWORD,
                 reinterpret_cast<const BYTE*>(&value), sizeof(DWORD));
}

// Validates a saved workspace-coordinate rect against currently connected
// monitors so the window is never restored off-screen. Outputs both the
// validated workspace rect (for SetWindowPlacement) and screen rect (for
// CreateWindow), plus the target monitor's work area.
void ValidateSavedRect(RECT* workspace_rect,
                       RECT* out_screen_rect,
                       RECT* out_monitor_work) {
  HMONITOR monitor = MonitorFromRect(workspace_rect, MONITOR_DEFAULTTONULL);
  bool offscreen = (monitor == nullptr);
  if (offscreen) {
    const POINT primary_pt = {0, 0};
    monitor = MonitorFromPoint(primary_pt, MONITOR_DEFAULTTOPRIMARY);
  }

  MONITORINFO mi{};
  mi.cbSize = sizeof(MONITORINFO);
  if (!GetMonitorInfoW(monitor, &mi)) {
    *out_screen_rect = *workspace_rect;
    *out_monitor_work = *workspace_rect;
    return;
  }

  const RECT work = mi.rcWork;
  const LONG work_w = work.right - work.left;
  const LONG work_h = work.bottom - work.top;
  const LONG offset_x = work.left - mi.rcMonitor.left;
  const LONG offset_y = work.top - mi.rcMonitor.top;

  LONG w = std::clamp(workspace_rect->right - workspace_rect->left,
                      kMinWindowWidth, std::max(kMinWindowWidth, work_w));
  LONG h = std::clamp(workspace_rect->bottom - workspace_rect->top,
                      kMinWindowHeight, std::max(kMinWindowHeight, work_h));

  RECT screen_rect;
  if (offscreen) {
    screen_rect.left = work.left + (work_w - w) / 2;
    screen_rect.top = work.top + (work_h - h) / 2;
    screen_rect.right = screen_rect.left + w;
    screen_rect.bottom = screen_rect.top + h;
  } else {
    screen_rect.left = workspace_rect->left + offset_x;
    screen_rect.top = workspace_rect->top + offset_y;
    screen_rect.right = screen_rect.left + w;
    screen_rect.bottom = screen_rect.top + h;

    // Ensure the titlebar and a usable portion of the window stay on-screen.
    if (screen_rect.top < work.top) {
      screen_rect.top = work.top;
      screen_rect.bottom = screen_rect.top + h;
    }
    if (screen_rect.top > work.bottom - 80) {
      screen_rect.top = std::max(work.top, work.bottom - h);
      screen_rect.bottom = screen_rect.top + h;
    }
    if (screen_rect.right < work.left + 120) {
      screen_rect.left = work.left;
      screen_rect.right = screen_rect.left + w;
    }
    if (screen_rect.left > work.right - 120) {
      screen_rect.left = std::max(work.left, work.right - w);
      screen_rect.right = screen_rect.left + w;
    }
  }

  workspace_rect->left = screen_rect.left - offset_x;
  workspace_rect->top = screen_rect.top - offset_y;
  workspace_rect->right = screen_rect.right - offset_x;
  workspace_rect->bottom = screen_rect.bottom - offset_y;

  *out_screen_rect = screen_rect;
  *out_monitor_work = work;
}

/// Registry key for app theme preference.
///
/// A value of 0 indicates apps should use dark mode. A non-zero or missing
/// value indicates apps should use light mode.
constexpr const wchar_t kGetPreferredBrightnessRegKey[] =
  L"Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize";
constexpr const wchar_t kGetPreferredBrightnessRegValue[] = L"AppsUseLightTheme";

// The number of Win32Window objects that currently exist.
static int g_active_window_count = 0;

using EnableNonClientDpiScaling = BOOL __stdcall(HWND hwnd);

// Scale helper to convert logical scaler values to physical using passed in
// scale factor
int Scale(int source, double scale_factor) {
  return static_cast<int>(source * scale_factor);
}

// Dynamically loads the |EnableNonClientDpiScaling| from the User32 module.
// This API is only needed for PerMonitor V1 awareness mode.
void EnableFullDpiSupportIfAvailable(HWND hwnd) {
  HMODULE user32_module = LoadLibraryA("User32.dll");
  if (!user32_module) {
    return;
  }
  auto enable_non_client_dpi_scaling =
      reinterpret_cast<EnableNonClientDpiScaling*>(
          GetProcAddress(user32_module, "EnableNonClientDpiScaling"));
  if (enable_non_client_dpi_scaling != nullptr) {
    enable_non_client_dpi_scaling(hwnd);
  }
  FreeLibrary(user32_module);
}

}  // namespace

// Manages the Win32Window's window class registration.
class WindowClassRegistrar {
 public:
  ~WindowClassRegistrar() = default;

  // Returns the singleton registrar instance.
  static WindowClassRegistrar* GetInstance() {
    if (!instance_) {
      instance_ = new WindowClassRegistrar();
    }
    return instance_;
  }

  // Returns the name of the window class, registering the class if it hasn't
  // previously been registered.
  const wchar_t* GetWindowClass();

  // Unregisters the window class. Should only be called if there are no
  // instances of the window.
  void UnregisterWindowClass();

 private:
  WindowClassRegistrar() = default;

  static WindowClassRegistrar* instance_;

  bool class_registered_ = false;
};

WindowClassRegistrar* WindowClassRegistrar::instance_ = nullptr;

const wchar_t* WindowClassRegistrar::GetWindowClass() {
  if (!class_registered_) {
    WNDCLASS window_class{};
    window_class.hCursor = LoadCursor(nullptr, IDC_ARROW);
    window_class.lpszClassName = kWindowClassName;
    window_class.style = CS_HREDRAW | CS_VREDRAW;
    window_class.cbClsExtra = 0;
    window_class.cbWndExtra = 0;
    window_class.hInstance = GetModuleHandle(nullptr);
    window_class.hIcon =
        LoadIcon(window_class.hInstance, MAKEINTRESOURCE(IDI_APP_ICON));
    window_class.hbrBackground = 0;
    window_class.lpszMenuName = nullptr;
    window_class.lpfnWndProc = Win32Window::WndProc;
    RegisterClass(&window_class);
    class_registered_ = true;
  }
  return kWindowClassName;
}

void WindowClassRegistrar::UnregisterWindowClass() {
  UnregisterClass(kWindowClassName, nullptr);
  class_registered_ = false;
}

Win32Window::Win32Window() {
  ++g_active_window_count;
}

Win32Window::~Win32Window() {
  --g_active_window_count;
  Destroy();
}

bool Win32Window::Create(const std::wstring& title,
                         const Point& origin,
                         const Size& size) {
  Destroy();
  placement_initialized_ = false;
  has_saved_state_ = false;
  saved_maximized_ = false;

  const wchar_t* window_class =
      WindowClassRegistrar::GetInstance()->GetWindowClass();

  RECT initial_rect = {0, 0, 0, 0};
  if (LoadSavedWindowState(&saved_normal_rect_, &saved_maximized_)) {
    RECT screen_rect = {0, 0, 0, 0};
    RECT monitor_work = {0, 0, 0, 0};
    ValidateSavedRect(&saved_normal_rect_, &screen_rect, &monitor_work);
    has_saved_state_ = true;
    // If reopening maximized, create the hidden window at the target monitor's
    // work-area size so Flutter renders the very first frame at full size.
    initial_rect = saved_maximized_ ? monitor_work : screen_rect;
  } else {
    const POINT target_point = {static_cast<LONG>(origin.x),
                                static_cast<LONG>(origin.y)};
    HMONITOR monitor =
        MonitorFromPoint(target_point, MONITOR_DEFAULTTONEAREST);
    UINT dpi = FlutterDesktopGetDpiForMonitor(monitor);
    double scale_factor = dpi / 96.0;

    LONG width = Scale(size.width, scale_factor);
    LONG height = Scale(size.height, scale_factor);
    LONG left = Scale(origin.x, scale_factor);
    LONG top = Scale(origin.y, scale_factor);

    MONITORINFO mi{};
    mi.cbSize = sizeof(MONITORINFO);
    if (GetMonitorInfoW(monitor, &mi)) {
      const RECT work = mi.rcWork;
      const LONG work_w = work.right - work.left;
      const LONG work_h = work.bottom - work.top;
      width = std::clamp(width, kMinWindowWidth,
                         std::max(kMinWindowWidth, work_w - 32));
      height = std::clamp(height, kMinWindowHeight,
                          std::max(kMinWindowHeight, work_h - 32));
      left = work.left + (work_w - width) / 2;
      top = work.top + (work_h - height) / 2;
    }

    initial_rect = {left, top, left + width, top + height};
  }

  HWND window = CreateWindow(
      window_class, title.c_str(), WS_OVERLAPPEDWINDOW, initial_rect.left,
      initial_rect.top, initial_rect.right - initial_rect.left,
      initial_rect.bottom - initial_rect.top, nullptr, nullptr,
      GetModuleHandle(nullptr), this);

  if (!window) {
    return false;
  }

  UpdateTheme(window);

  return OnCreate();
}

bool Win32Window::Show() {
  if (!window_handle_) {
    return false;
  }

  BOOL shown = FALSE;
  if (has_saved_state_) {
    WINDOWPLACEMENT wp{};
    wp.length = sizeof(WINDOWPLACEMENT);
    wp.flags = 0;
    wp.showCmd = saved_maximized_ ? SW_SHOWMAXIMIZED : SW_SHOWNORMAL;
    wp.rcNormalPosition = saved_normal_rect_;
    shown = SetWindowPlacement(window_handle_, &wp);
  } else {
    shown = ShowWindow(window_handle_, SW_SHOWNORMAL);
  }

  placement_initialized_ = true;
  BringToFront();
  return shown != FALSE;
}

void Win32Window::BringToFront() {
  if (!window_handle_) {
    return;
  }

  if (IsIconic(window_handle_)) {
    WINDOWPLACEMENT wp{};
    wp.length = sizeof(WINDOWPLACEMENT);
    if (GetWindowPlacement(window_handle_, &wp) &&
        (wp.flags & WPF_RESTORETOMAXIMIZED) != 0) {
      ShowWindow(window_handle_, SW_SHOWMAXIMIZED);
    } else {
      ShowWindow(window_handle_, SW_RESTORE);
    }
  } else if (!IsWindowVisible(window_handle_)) {
    ShowWindow(window_handle_, SW_SHOW);
  }

  HWND fg = GetForegroundWindow();
  DWORD fg_thread = fg ? GetWindowThreadProcessId(fg, nullptr) : 0;
  DWORD my_thread = GetCurrentThreadId();
  bool attached = false;
  if (fg_thread != 0 && fg_thread != my_thread) {
    attached = AttachThreadInput(fg_thread, my_thread, TRUE) != 0;
  }

  BringWindowToTop(window_handle_);
  // Temporary topmost pulse reliably raises the window above other desktop apps
  // without keeping it pinned always-on-top afterwards.
  SetWindowPos(window_handle_, HWND_TOPMOST, 0, 0, 0, 0,
               SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW);
  SetWindowPos(window_handle_, HWND_NOTOPMOST, 0, 0, 0, 0,
               SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW);
  SetForegroundWindow(window_handle_);
  SetActiveWindow(window_handle_);
  if (child_content_ != nullptr) {
    SetFocus(child_content_);
  }

  if (attached) {
    AttachThreadInput(fg_thread, my_thread, FALSE);
  }
}

void Win32Window::SaveWindowState() {
  if (!window_handle_ || !placement_initialized_) {
    return;
  }

  WINDOWPLACEMENT wp{};
  wp.length = sizeof(WINDOWPLACEMENT);
  if (!GetWindowPlacement(window_handle_, &wp)) {
    return;
  }

  bool maximized = false;
  if (wp.showCmd == SW_SHOWMAXIMIZED) {
    maximized = true;
  } else if (wp.showCmd == SW_SHOWMINIMIZED) {
    maximized = (wp.flags & WPF_RESTORETOMAXIMIZED) != 0;
  }

  RECT normal_ws = wp.rcNormalPosition;
  if (wp.showCmd == SW_SHOWNORMAL) {
    // Capture the live window rect as well so Windows Snap (half-screen)
    // sizes are remembered faithfully on next launch.
    RECT wr{};
    if (GetWindowRect(window_handle_, &wr)) {
      const LONG w = wr.right - wr.left;
      const LONG h = wr.bottom - wr.top;
      if (w >= kMinWindowWidth && h >= kMinWindowHeight) {
        HMONITOR mon = MonitorFromRect(&wr, MONITOR_DEFAULTTONEAREST);
        MONITORINFO mi{};
        mi.cbSize = sizeof(MONITORINFO);
        if (GetMonitorInfoW(mon, &mi)) {
          const LONG ox = mi.rcWork.left - mi.rcMonitor.left;
          const LONG oy = mi.rcWork.top - mi.rcMonitor.top;
          normal_ws.left = wr.left - ox;
          normal_ws.top = wr.top - oy;
          normal_ws.right = wr.right - ox;
          normal_ws.bottom = wr.bottom - oy;
        }
      }
    }
  }

  const LONG width = normal_ws.right - normal_ws.left;
  const LONG height = normal_ws.bottom - normal_ws.top;
  if (width < kMinWindowWidth || height < kMinWindowHeight ||
      width > kMaxWindowExtent || height > kMaxWindowExtent) {
    return;
  }

  HKEY key = nullptr;
  if (RegCreateKeyExW(HKEY_CURRENT_USER, kWindowStateRegKey, 0, nullptr,
                      REG_OPTION_NON_VOLATILE, KEY_WRITE, nullptr, &key,
                      nullptr) != ERROR_SUCCESS) {
    return;
  }

  WriteRegDword(key, L"Left", static_cast<DWORD>(normal_ws.left));
  WriteRegDword(key, L"Top", static_cast<DWORD>(normal_ws.top));
  WriteRegDword(key, L"Right", static_cast<DWORD>(normal_ws.right));
  WriteRegDword(key, L"Bottom", static_cast<DWORD>(normal_ws.bottom));
  WriteRegDword(key, L"Maximized", maximized ? 1u : 0u);
  WriteRegDword(key, L"Valid", 1u);
  RegCloseKey(key);
}

// static
LRESULT CALLBACK Win32Window::WndProc(HWND const window,
                                      UINT const message,
                                      WPARAM const wparam,
                                      LPARAM const lparam) noexcept {
  if (message == WM_NCCREATE) {
    auto window_struct = reinterpret_cast<CREATESTRUCT*>(lparam);
    SetWindowLongPtr(window, GWLP_USERDATA,
                     reinterpret_cast<LONG_PTR>(window_struct->lpCreateParams));

    auto that = static_cast<Win32Window*>(window_struct->lpCreateParams);
    EnableFullDpiSupportIfAvailable(window);
    that->window_handle_ = window;
  } else if (Win32Window* that = GetThisFromHandle(window)) {
    return that->MessageHandler(window, message, wparam, lparam);
  }

  return DefWindowProc(window, message, wparam, lparam);
}

LRESULT
Win32Window::MessageHandler(HWND hwnd,
                            UINT const message,
                            WPARAM const wparam,
                            LPARAM const lparam) noexcept {
  switch (message) {
    case WM_DESTROY:
      SaveWindowState();
      window_handle_ = nullptr;
      Destroy();
      if (quit_on_close_) {
        PostQuitMessage(0);
      }
      return 0;

    case WM_EXITSIZEMOVE:
      SaveWindowState();
      break;

    case WM_DPICHANGED: {
      auto newRectSize = reinterpret_cast<RECT*>(lparam);
      LONG newWidth = newRectSize->right - newRectSize->left;
      LONG newHeight = newRectSize->bottom - newRectSize->top;

      SetWindowPos(hwnd, nullptr, newRectSize->left, newRectSize->top, newWidth,
                   newHeight, SWP_NOZORDER | SWP_NOACTIVATE);

      return 0;
    }
    case WM_SIZE: {
      RECT rect = GetClientArea();
      if (child_content_ != nullptr) {
        // Size and position the child window.
        MoveWindow(child_content_, rect.left, rect.top, rect.right - rect.left,
                   rect.bottom - rect.top, TRUE);
      }
      if (wparam == SIZE_MAXIMIZED || wparam == SIZE_RESTORED) {
        SaveWindowState();
      }
      return 0;
    }

    case WM_ACTIVATE:
      if (child_content_ != nullptr) {
        SetFocus(child_content_);
      }
      return 0;

    case WM_DWMCOLORIZATIONCOLORCHANGED:
      UpdateTheme(hwnd);
      return 0;
  }

  return DefWindowProc(window_handle_, message, wparam, lparam);
}

void Win32Window::Destroy() {
  OnDestroy();

  if (window_handle_) {
    DestroyWindow(window_handle_);
    window_handle_ = nullptr;
  }
  if (g_active_window_count == 0) {
    WindowClassRegistrar::GetInstance()->UnregisterWindowClass();
  }
}

Win32Window* Win32Window::GetThisFromHandle(HWND const window) noexcept {
  return reinterpret_cast<Win32Window*>(
      GetWindowLongPtr(window, GWLP_USERDATA));
}

void Win32Window::SetChildContent(HWND content) {
  child_content_ = content;
  SetParent(content, window_handle_);
  RECT frame = GetClientArea();

  MoveWindow(content, frame.left, frame.top, frame.right - frame.left,
             frame.bottom - frame.top, true);

  SetFocus(child_content_);
}

RECT Win32Window::GetClientArea() {
  RECT frame;
  GetClientRect(window_handle_, &frame);
  return frame;
}

HWND Win32Window::GetHandle() {
  return window_handle_;
}

void Win32Window::SetQuitOnClose(bool quit_on_close) {
  quit_on_close_ = quit_on_close;
}

bool Win32Window::OnCreate() {
  // No-op; provided for subclasses.
  return true;
}

void Win32Window::OnDestroy() {
  // No-op; provided for subclasses.
}

void Win32Window::UpdateTheme(HWND const window) {
  DWORD light_mode;
  DWORD light_mode_size = sizeof(light_mode);
  LSTATUS result = RegGetValue(HKEY_CURRENT_USER, kGetPreferredBrightnessRegKey,
                               kGetPreferredBrightnessRegValue,
                               RRF_RT_REG_DWORD, nullptr, &light_mode,
                               &light_mode_size);

  if (result == ERROR_SUCCESS) {
    BOOL enable_dark_mode = light_mode == 0;
    DwmSetWindowAttribute(window, DWMWA_USE_IMMERSIVE_DARK_MODE,
                          &enable_dark_mode, sizeof(enable_dark_mode));
  }
}
