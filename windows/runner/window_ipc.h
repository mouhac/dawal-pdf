#ifndef RUNNER_WINDOW_IPC_H_
#define RUNNER_WINDOW_IPC_H_

#include <windows.h>

// Identifiants IPC utilisés pour le mode instance unique de Dawal PDF :
// lorsqu'une seconde instance est lancée (icône Bureau ou double-clic sur un PDF),
// elle transmet ses arguments à la fenêtre déjà ouverte et la ramène au premier plan.
constexpr const wchar_t kDawalWindowClassName[] = L"DAWAL_PDF_MAIN_WINDOW";
constexpr const wchar_t kDawalSingleInstanceMutex[] =
    L"Local\\DawalPDF_SingleInstance_Mutex_v1";

// Code WM_COPYDATA : réactiver simplement la fenêtre déjà ouverte.
constexpr ULONG_PTR kCopyDataActivate = 0x44415741;
// Code WM_COPYDATA : ouvrir une ou plusieurs pistes UTF-8 séparées par '\n' et réactiver.
constexpr ULONG_PTR kCopyDataOpenFiles = 0x44415746;

#endif  // RUNNER_WINDOW_IPC_H_
