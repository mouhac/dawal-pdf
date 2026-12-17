#include <flutter/dart_project.h>
#include <flutter/flutter_view_controller.h>
#include <windows.h>

#include <string>

#include "flutter_window.h"
#include "utils.h"
#include "window_ipc.h"

int APIENTRY wWinMain(_In_ HINSTANCE instance, _In_opt_ HINSTANCE prev,
                      _In_ wchar_t *command_line, _In_ int show_command) {
  // Attach to console when present (e.g., 'flutter run') or create a
  // new console when running with a debugger.
  if (!::AttachConsole(ATTACH_PARENT_PROCESS) && ::IsDebuggerPresent()) {
    CreateAndAttachConsole();
  }

  // Initialize COM, so that it is available for use in the library and/or
  // plugins.
  ::CoInitializeEx(nullptr, COINIT_APARTMENTTHREADED);

  std::vector<std::string> command_line_arguments =
      GetCommandLineArguments();

  // Mode instance unique : si Dawal PDF est déjà ouvert (même en arrière-plan
  // ou réduit), on lui transfère les éventuels PDF à ouvrir et on le ramène
  // immédiatement au premier plan.
  HANDLE instance_mutex =
      ::CreateMutexW(nullptr, FALSE, kDawalSingleInstanceMutex);
  if (instance_mutex != nullptr &&
      ::GetLastError() == ERROR_ALREADY_EXISTS) {
    HWND existing = nullptr;
    for (int attempt = 0; attempt < 30; ++attempt) {
      existing = ::FindWindowW(kDawalWindowClassName, nullptr);
      if (existing != nullptr) {
        break;
      }
      ::Sleep(50);
    }
    if (existing != nullptr) {
      DWORD existing_pid = 0;
      ::GetWindowThreadProcessId(existing, &existing_pid);
      if (existing_pid != 0) {
        ::AllowSetForegroundWindow(existing_pid);
      }

      std::string payload;
      for (const auto& arg : command_line_arguments) {
        if (!arg.empty()) {
          if (!payload.empty()) {
            payload.push_back('\n');
          }
          payload += arg;
        }
      }

      COPYDATASTRUCT cds{};
      cds.dwData = payload.empty() ? kCopyDataActivate : kCopyDataOpenFiles;
      cds.cbData = static_cast<DWORD>(payload.size());
      cds.lpData = payload.empty() ? nullptr
                                   : const_cast<char*>(payload.data());
      DWORD_PTR send_result = 0;
      ::SendMessageTimeoutW(existing, WM_COPYDATA, 0,
                            reinterpret_cast<LPARAM>(&cds),
                            SMTO_ABORTIFHUNG | SMTO_NORMAL, 3000,
                            &send_result);

      if (::IsIconic(existing)) {
        WINDOWPLACEMENT wp{};
        wp.length = sizeof(WINDOWPLACEMENT);
        if (::GetWindowPlacement(existing, &wp) &&
            (wp.flags & WPF_RESTORETOMAXIMIZED) != 0) {
          ::ShowWindow(existing, SW_SHOWMAXIMIZED);
        } else {
          ::ShowWindow(existing, SW_RESTORE);
        }
      }
      ::SetForegroundWindow(existing);

      ::CloseHandle(instance_mutex);
      ::CoUninitialize();
      return EXIT_SUCCESS;
    }
  }

  flutter::DartProject project(L"data");
  project.set_dart_entrypoint_arguments(std::move(command_line_arguments));

  FlutterWindow window(project);
  Win32Window::Point origin(10, 10);
  Win32Window::Size size(1360, 860);
  if (!window.Create(L"Dawal PDF", origin, size)) {
    if (instance_mutex != nullptr) {
      ::CloseHandle(instance_mutex);
    }
    ::CoUninitialize();
    return EXIT_FAILURE;
  }
  window.SetQuitOnClose(true);

  ::MSG msg;
  while (::GetMessage(&msg, nullptr, 0, 0)) {
    ::TranslateMessage(&msg);
    ::DispatchMessage(&msg);
  }

  if (instance_mutex != nullptr) {
    ::CloseHandle(instance_mutex);
  }
  ::CoUninitialize();
  return EXIT_SUCCESS;
}
