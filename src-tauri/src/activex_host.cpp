#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <oleauto.h>
#include <cstdio>
#include <memory>
#include <utility>
#include <new>
#include <cstdint>
#include <climits>

namespace {
constexpr wchar_t client_class[] = L"{A0C63C30-F08D-4AB4-907C-34905D770C7D}";
constexpr IID client_interface = {0x7ed92c39, 0xeb38, 0x4927, {0xa7, 0x0a, 0x70, 0x8a, 0xc5, 0xa5, 0x93, 0x21}};
constexpr IID nonscriptable_interface = {0xb3378d90, 0x0728, 0x45c7, {0x8e, 0xd7, 0xb6, 0x15, 0x9f, 0xb9, 0x22, 0x19}};
constexpr IID extended_settings_interface = {0x302d8188, 0x0052, 0x4807, {0x80, 0x6a, 0x36, 0x2b, 0x62, 0x8f, 0x9a, 0xc5}};
constexpr IID password_interface = {0xc1e6743a, 0x41c1, 0x4a74, {0x83, 0x2a, 0x0d, 0xd0, 0x6c, 0x1c, 0x7a, 0x0e}};
constexpr wchar_t reconnect_property[] = L"RdpQuickPendingReconnect";
constexpr UINT_PTR reconnect_timer = 0x524450;
constexpr int prompt_for_credentials_slot = 19;

// mstscax exposes IMsRdpExtendedSettings through IUnknown in this method order.
struct IMsRdpExtendedSettings : IUnknown {
    virtual HRESULT STDMETHODCALLTYPE put_Property(BSTR name, VARIANT* value) = 0;
    virtual HRESULT STDMETHODCALLTYPE get_Property(BSTR name, VARIANT* value) = 0;
};

struct ClearCredential {
    void operator()(BSTR secret) const {
        SecureZeroMemory(secret, SysStringByteLen(secret));
        SysFreeString(secret);
    }
};
using CredentialBuffer = std::unique_ptr<wchar_t, ClearCredential>;

struct Host {
    HWND window;
    IDispatch* client;
    bool ole_initialized;
    bool app_supplied_credential;
    unsigned int reconnect_width;
    unsigned int reconnect_height;
    CredentialBuffer reconnect_credential;
    ULONGLONG reconnect_deadline;
    bool reconnect_armed;
    bool overlay_region;
    Host* next;
};

struct WebViewClip {
    HWND parent;
    HWND window;
    HRGN original_region;
    WebViewClip* next;
};

thread_local WebViewClip* webview_clips = nullptr;
thread_local Host* hosts = nullptr;

struct CycleHook {
    HHOOK hook = nullptr;
    void (*callback)(int) = nullptr;
    bool pressed_left = false;
    bool pressed_right = false;
    bool pressed_search = false;
    ~CycleHook() { if (hook) UnhookWindowsHookEx(hook); }
};
thread_local CycleHook cycle_hook;

LRESULT CALLBACK intercept_cycle(int code, WPARAM removed, LPARAM message_pointer) {
    if (code >= 0 && removed == PM_REMOVE && message_pointer) {
        auto message = reinterpret_cast<MSG*>(message_pointer);
        if ((message->wParam == VK_LEFT || message->wParam == VK_RIGHT || message->wParam == 'P') &&
            (message->message == WM_KEYDOWN || message->message == WM_SYSKEYDOWN ||
             message->message == WM_KEYUP || message->message == WM_SYSKEYUP)) {
            HWND active_host = nullptr;
            HWND focus = GetFocus();
            for (Host* host = hosts; host; host = host->next) {
                if (IsWindowVisible(host->window) &&
                    (message->hwnd == host->window || IsChild(host->window, message->hwnd)) &&
                    (focus == host->window || IsChild(host->window, focus))) {
                    active_host = host->window;
                    break;
                }
            }
            const bool search = message->wParam == 'P';
            bool& pressed = search ? cycle_hook.pressed_search :
                (message->wParam == VK_LEFT ? cycle_hook.pressed_left : cycle_hook.pressed_right);
            const bool key_down = message->message == WM_KEYDOWN || message->message == WM_SYSKEYDOWN;
            const bool alt_down = (message->lParam & (1LL << 29)) || (GetKeyState(VK_MENU) & 0x8000);
            const bool ctrl_down = (GetKeyState(VK_CONTROL) & 0x8000) != 0;
            const bool first_press = !(message->lParam & (1LL << 30));
            if (active_host && key_down && (pressed ||
                (first_press && (search ? (ctrl_down && !alt_down) : (alt_down && !ctrl_down))))) {
                int direction = search ? 0 : (message->wParam == VK_LEFT ? -1 : 1);
                bool notify = !pressed;
                pressed = true;
                message->message = WM_NULL;
                if (notify && cycle_hook.callback) cycle_hook.callback(direction);
            } else if (!key_down && pressed) {
                pressed = false;
                if (active_host) message->message = WM_NULL;
            }
        }
    }
    return CallNextHookEx(cycle_hook.hook, code, removed, message_pointer);
}

HRESULT overlay_screen_rect(HWND parent, int x, int y, int width, int height, RECT* rectangle) {
    if (width <= 0 || height <= 0) return E_INVALIDARG;
    POINT origin = {0, 0};
    if (!ClientToScreen(parent, &origin)) return E_FAIL;
    const int64_t left = static_cast<int64_t>(origin.x) + x;
    const int64_t top = static_cast<int64_t>(origin.y) + y;
    const int64_t right = left + width;
    const int64_t bottom = top + height;
    if (left < LONG_MIN || top < LONG_MIN || right > LONG_MAX || bottom > LONG_MAX) return E_INVALIDARG;
    *rectangle = {static_cast<LONG>(left), static_cast<LONG>(top), static_cast<LONG>(right), static_cast<LONG>(bottom)};
    return S_OK;
}

HRESULT restore_webview_clip(WebViewClip** entry) {
    WebViewClip* clip = *entry;
    if (!clip) return S_OK;
    if (IsWindow(clip->window) && GetParent(clip->window) == clip->parent) {
        HRGN region = nullptr;
        if (clip->original_region) {
            region = CreateRectRgn(0, 0, 0, 0);
            if (!region) return E_OUTOFMEMORY;
            if (CombineRgn(region, clip->original_region, nullptr, RGN_COPY) == ERROR) {
                DeleteObject(region);
                return E_FAIL;
            }
        }
        if (!SetWindowRgn(clip->window, region, TRUE)) {
            if (region) DeleteObject(region);
            return E_FAIL;
        }
    }
    if (clip->original_region) DeleteObject(clip->original_region);
    *entry = clip->next;
    delete clip;
    return S_OK;
}

HRESULT invoke(IDispatch* object, const wchar_t* name, WORD flags, VARIANT* argument, VARIANT* result) {
    LPOLESTR member = const_cast<LPOLESTR>(name);
    DISPID member_id;
    HRESULT code = object->GetIDsOfNames(IID_NULL, &member, 1, LOCALE_USER_DEFAULT, &member_id);
    if (FAILED(code)) return code;
    DISPID property_put = DISPID_PROPERTYPUT;
    DISPPARAMS parameters = {};
    if (argument) {
        parameters.rgvarg = argument;
        parameters.cArgs = 1;
        parameters.rgdispidNamedArgs = &property_put;
        parameters.cNamedArgs = 1;
    }
    EXCEPINFO exception = {};
    code = object->Invoke(member_id, IID_NULL, LOCALE_USER_DEFAULT, flags, &parameters, result, &exception, nullptr);
    SysFreeString(exception.bstrSource);
    SysFreeString(exception.bstrDescription);
    SysFreeString(exception.bstrHelpFile);
    return code;
}

HRESULT get_number(IDispatch* object, const wchar_t* name, int* result) {
    VARIANT value;
    VariantInit(&value);
    HRESULT code = invoke(object, name, DISPATCH_PROPERTYGET, nullptr, &value);
    if (SUCCEEDED(code)) code = VariantChangeType(&value, &value, 0, VT_I4);
    if (SUCCEEDED(code)) *result = value.lVal;
    VariantClear(&value);
    return code;
}

HRESULT put_number(IDispatch* object, const wchar_t* name, long value) {
    VARIANT argument;
    VariantInit(&argument);
    argument.vt = VT_I4;
    argument.lVal = value;
    return invoke(object, name, DISPATCH_PROPERTYPUT, &argument, nullptr);
}

HRESULT put_flag(IDispatch* object, const wchar_t* name, bool enabled) {
    VARIANT argument = {};
    argument.vt = VT_BOOL;
    argument.boolVal = enabled ? VARIANT_TRUE : VARIANT_FALSE;
    return invoke(object, name, DISPATCH_PROPERTYPUT, &argument, nullptr);
}

HRESULT put_string(IDispatch* object, const wchar_t* name, const wchar_t* value) {
    VARIANT argument;
    VariantInit(&argument);
    argument.vt = VT_BSTR;
    argument.bstrVal = SysAllocString(value);
    if (!argument.bstrVal) return E_OUTOFMEMORY;
    HRESULT code = invoke(object, name, DISPATCH_PROPERTYPUT, &argument, nullptr);
    VariantClear(&argument);
    return code;
}

HRESULT get_object(IDispatch* object, const wchar_t* name, IDispatch** result) {
    VARIANT value;
    VariantInit(&value);
    HRESULT code = invoke(object, name, DISPATCH_PROPERTYGET, nullptr, &value);
    if (SUCCEEDED(code)) {
        if (value.vt == VT_DISPATCH && value.pdispVal) {
            *result = value.pdispVal;
            value.vt = VT_EMPTY;
        } else {
            code = E_NOINTERFACE;
        }
    }
    VariantClear(&value);
    return code;
}

HRESULT put_nonscriptable_flag(IUnknown* settings, int slot, bool enabled) {
    auto methods = *reinterpret_cast<void***>(settings);
    using SetFlag = HRESULT (STDMETHODCALLTYPE *)(IUnknown*, VARIANT_BOOL);
    return reinterpret_cast<SetFlag>(methods[slot])(settings, enabled ? VARIANT_TRUE : VARIANT_FALSE);
}

HRESULT configure_nonscriptable(IDispatch* client, bool supplied_password) {
    IUnknown* settings = nullptr;
    HRESULT code = client->QueryInterface(nonscriptable_interface, reinterpret_cast<void**>(&settings));
    if (FAILED(code)) return code;
    // IMsRdpClientNonScriptable3 follows IUnknown, ten base methods, two
    // device methods, and two UI-parent methods. These slots are from the
    // installed mstscax type library; all five setters take VARIANT_BOOL.
    const int settings_slots[] = { prompt_for_credentials_slot, 21, 23, 25, 27 };
    for (const auto setting : settings_slots) {
        code = put_nonscriptable_flag(settings, setting,
            setting < 25 && !(setting == prompt_for_credentials_slot && supplied_password));
        if (FAILED(code)) break;
    }
    settings->Release();
    return code;
}

HRESULT set_credential_prompt(IDispatch* client, bool prompt) {
    IUnknown* settings = nullptr;
    HRESULT code = client->QueryInterface(nonscriptable_interface, reinterpret_cast<void**>(&settings));
    if (FAILED(code)) return code;
    code = put_nonscriptable_flag(settings, prompt_for_credentials_slot, prompt);
    settings->Release();
    return code;
}

HRESULT apply_credential(IDispatch* client, BSTR secret) {
    IUnknown* settings = nullptr;
    HRESULT code = client->QueryInterface(password_interface, reinterpret_cast<void**>(&settings));
    if (FAILED(code)) return code;
    auto methods = *reinterpret_cast<void***>(settings);
    // IMsTscNonScriptable::put_ClearTextPassword and ResetPassword.
    const int slot = secret ? 3 : 12;
    static HMODULE system_control = LoadLibraryExW(L"mstscax.dll", nullptr, LOAD_LIBRARY_SEARCH_SYSTEM32);
    HMODULE owner = nullptr;
    if (!system_control || !GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
        reinterpret_cast<LPCWSTR>(methods[slot]), &owner) || owner != system_control) {
        settings->Release();
        return E_ACCESSDENIED;
    }
    using SetPassword = HRESULT (STDMETHODCALLTYPE *)(IUnknown*, BSTR);
    using ResetPassword = HRESULT (STDMETHODCALLTYPE *)(IUnknown*);
    code = secret ? reinterpret_cast<SetPassword>(methods[slot])(settings, secret)
                  : reinterpret_cast<ResetPassword>(methods[slot])(settings);
    settings->Release();
    return code;
}

HRESULT set_desktop_scale(IDispatch* client, unsigned short scale_percent) {
    IMsRdpExtendedSettings* settings = nullptr;
    HRESULT code = client->QueryInterface(extended_settings_interface, reinterpret_cast<void**>(&settings));
    if (FAILED(code)) return code;
    BSTR name = SysAllocString(L"DesktopScaleFactor");
    if (!name) {
        settings->Release();
        return E_OUTOFMEMORY;
    }
    VARIANT scale = {};
    scale.vt = VT_UI4;
    scale.ulVal = scale_percent;
    code = settings->put_Property(name, &scale);
    if (SUCCEEDED(code)) {
        VARIANT actual = {};
        code = settings->get_Property(name, &actual);
        if (SUCCEEDED(code) && (actual.vt != VT_UI4 || actual.ulVal != scale_percent)) code = E_FAIL;
        VariantClear(&actual);
    }
    SysFreeString(name);
    settings->Release();
    return code;
}

bool is_live_host(const Host* host, const IDispatch* client) {
    for (auto current = hosts; current; current = current->next) {
        if (current == host) return current->client == client;
    }
    return false;
}

HRESULT connect_with_size(Host* host, IDispatch* client, unsigned int width, unsigned int height,
    CredentialBuffer credential, const char** stage) {
    *stage = "set desktop width";
    HRESULT code = put_number(client, L"DesktopWidth", static_cast<long>(width));
    if (FAILED(code)) return code;
    *stage = "set desktop height";
    code = put_number(client, L"DesktopHeight", static_cast<long>(height));
    if (FAILED(code)) return code;
    if (!is_live_host(host, client)) return E_ABORT;
    const bool supplied = credential != nullptr;
    if (supplied || host->app_supplied_credential) {
        if (!supplied) {
            *stage = "enable credential prompt";
            code = set_credential_prompt(client, true);
            if (FAILED(code)) return code;
        }
        *stage = supplied ? "supply credentials" : "clear credentials";
        code = apply_credential(client, credential.get());
        credential.reset();
        if (FAILED(code)) return code;
        if (!is_live_host(host, client)) return E_ABORT;
        host->app_supplied_credential = supplied;
        if (supplied) {
            *stage = "disable credential prompt";
            code = set_credential_prompt(client, false);
            if (FAILED(code)) return code;
        }
    }
    *stage = "connect";
    if (!is_live_host(host, client)) return E_ABORT;
    return invoke(client, L"Connect", DISPATCH_METHOD, nullptr, nullptr);
}

void cancel_reconnect(Host* host) {
    host->reconnect_credential.reset();
    if (!host->reconnect_deadline) return;
    KillTimer(host->window, reconnect_timer);
    RemovePropW(host->window, reconnect_property);
    host->reconnect_deadline = 0;
    host->reconnect_armed = false;
}

void CALLBACK finish_reconnect(HWND window, UINT, UINT_PTR, DWORD) {
    auto host = static_cast<Host*>(GetPropW(window, reconnect_property));
    if (!host || !host->reconnect_armed) return;
    host->reconnect_armed = false;
    auto client = host->client;
    client->AddRef();
    int state = 0;
    const HRESULT code = get_number(client, L"Connected", &state);
    if (GetPropW(window, reconnect_property) != host) {
        client->Release();
        return;
    }
    if (FAILED(code) || GetTickCount64() >= host->reconnect_deadline) {
        cancel_reconnect(host);
    } else if (state == 0) {
        // Change the desktop size after the control finishes disconnecting.
        const char* stage = nullptr;
        const HRESULT result = connect_with_size(host, client, host->reconnect_width, host->reconnect_height,
            std::move(host->reconnect_credential), &stage);
        if (GetPropW(window, reconnect_property) == host) cancel_reconnect(host);
        if (FAILED(result)) {
            // Status polling reads the disconnected control after the timer clears.
            char message[128];
            std::snprintf(message, sizeof(message), "RDP ActiveX reconnect: %s failed (0x%08lX)\n",
                stage, static_cast<unsigned long>(result));
            OutputDebugStringA(message);
        }
    } else {
        host->reconnect_armed = true;
    }
    client->Release();
}

void destroy(Host* host) {
    if (!host) return;
    Host** entry = &hosts;
    while (*entry && *entry != host) entry = &(*entry)->next;
    if (*entry) *entry = host->next;
    cancel_reconnect(host);
    if (host->client) {
        invoke(host->client, L"Disconnect", DISPATCH_METHOD, nullptr, nullptr);
        host->client->Release();
    }
    if (host->window) DestroyWindow(host->window);
    if (host->ole_initialized) OleUninitialize();
    delete host;
}
}

extern "C" long rdp_host_create(intptr_t parent, int x, int y, int width, int height,
    const wchar_t* server, unsigned short port, const wchar_t* user, const wchar_t* domain, const wchar_t* password,
    int desktop_width, int desktop_height, unsigned char color_depth, unsigned short scale_percent,
    bool redirect_clipboard, bool redirect_drives, bool redirect_printers, bool redirect_smart_cards,
    void** result, const char** stage) {
    *result = nullptr;
    *stage = "initialize OLE on UI thread";
    Host* host = new (std::nothrow) Host{};
    if (!host) return E_OUTOFMEMORY;
    HRESULT code = OleInitialize(nullptr);
    if (FAILED(code)) { delete host; return code; }
    host->ole_initialized = true;
    *stage = "load system ATL";
    static HMODULE atl = LoadLibraryExW(L"atl.dll", nullptr, LOAD_LIBRARY_SEARCH_SYSTEM32);
    if (!atl) { code = HRESULT_FROM_WIN32(GetLastError()); destroy(host); return FAILED(code) ? code : E_FAIL; }
    using Initialize = BOOL (WINAPI*)();
    using GetControl = HRESULT (WINAPI*)(HWND, IUnknown**);
    auto initialize = reinterpret_cast<Initialize>(GetProcAddress(atl, "AtlAxWinInit"));
    auto get_control = reinterpret_cast<GetControl>(GetProcAddress(atl, "AtlAxGetControl"));
    if (!initialize || !get_control || !initialize()) { destroy(host); return E_FAIL; }
    *stage = "create control window";
    host->window = CreateWindowExW(0, L"AtlAxWin", client_class, WS_CHILD | WS_CLIPCHILDREN | WS_CLIPSIBLINGS,
        x, y, width, height, reinterpret_cast<HWND>(parent), nullptr, GetModuleHandleW(nullptr), nullptr);
    if (!host->window) {
        code = HRESULT_FROM_WIN32(GetLastError());
        destroy(host);
        return FAILED(code) ? code : E_FAIL;
    }
    IUnknown* control = nullptr;
    *stage = "obtain RDP control";
    code = get_control(host->window, &control);
    if (SUCCEEDED(code)) {
        code = control->QueryInterface(client_interface, reinterpret_cast<void**>(&host->client));
        control->Release();
    }
    if (FAILED(code)) { destroy(host); return code; }

#define SETTING(label, expression) do { *stage = label; code = (expression); if (FAILED(code)) { destroy(host); return code; } } while (false)
    SETTING("set server", put_string(host->client, L"Server", server));
    if (*user) SETTING("set user", put_string(host->client, L"UserName", user));
    if (*domain) SETTING("set domain", put_string(host->client, L"Domain", domain));
    SETTING("set desktop width", put_number(host->client, L"DesktopWidth", desktop_width));
    SETTING("set desktop height", put_number(host->client, L"DesktopHeight", desktop_height));
    SETTING("set color depth", put_number(host->client, L"ColorDepth", color_depth));
    SETTING("set desktop scale factor", set_desktop_scale(host->client, scale_percent));
    SETTING("configure native authentication", configure_nonscriptable(host->client, password != nullptr));
    if (password) {
        CredentialBuffer credential(SysAllocString(password));
        SETTING("supply credentials", credential ? apply_credential(host->client, credential.get()) : E_OUTOFMEMORY);
        host->app_supplied_credential = true;
    }
    IDispatch* advanced = nullptr;
    SETTING("open advanced settings", get_object(host->client, L"AdvancedSettings9", &advanced));
    struct Property { const wchar_t* name; long value; const char* stage; };
    const Property properties[] = {
        { L"RDPPort", port, "set port" },
        { L"AuthenticationLevel", 0, "accept any server certificate" },
        { L"AudioRedirectionMode", 2, "disable audio redirection" },
    };
    for (const auto& property : properties) {
        *stage = property.stage;
        code = put_number(advanced, property.name, property.value);
        if (FAILED(code)) break;
    }
    if (SUCCEEDED(code)) {
        struct Flag { const wchar_t* name; bool enabled; const char* stage; };
        const Flag flags[] = {
            { L"SmartSizing", true, "enable smart sizing" },
            { L"RedirectClipboard", redirect_clipboard, "set clipboard redirection" },
            { L"RedirectDrives", redirect_drives, "set drive redirection" },
            { L"RedirectPrinters", redirect_printers, "set printer redirection" },
            { L"RedirectSmartCards", redirect_smart_cards, "set smart card redirection" },
            { L"RedirectPorts", false, "disable port redirection" },
            { L"RedirectDevices", false, "disable device redirection" },
            { L"RedirectPOSDevices", false, "disable POS redirection" },
            { L"AudioCaptureRedirectionMode", false, "disable microphone redirection" },
        };
        for (const auto& flag : flags) {
            *stage = flag.stage;
            code = put_flag(advanced, flag.name, flag.enabled);
            if (FAILED(code)) break;
        }
    }
    advanced->Release();
    if (FAILED(code)) { destroy(host); return code; }
#undef SETTING
    *result = host;
    host->next = hosts;
    hosts = host;
    return S_OK;
}

extern "C" long rdp_install_cycle_handler(void (*callback)(int)) {
    if (!callback) return E_INVALIDARG;
    if (!cycle_hook.hook) {
        cycle_hook.hook = SetWindowsHookExW(WH_GETMESSAGE, intercept_cycle, nullptr, GetCurrentThreadId());
        if (!cycle_hook.hook) {
            HRESULT code = HRESULT_FROM_WIN32(GetLastError());
            return FAILED(code) ? code : E_FAIL;
        }
    }
    cycle_hook.callback = callback;
    return S_OK;
}

extern "C" long rdp_host_connect(void* handle) {
    return invoke(static_cast<Host*>(handle)->client, L"Connect", DISPATCH_METHOD, nullptr, nullptr);
}

extern "C" long rdp_host_connection_state(void* handle, int* state) {
    auto host = static_cast<Host*>(handle);
    if (host->reconnect_deadline) {
        *state = 2;
        return S_OK;
    }
    return get_number(host->client, L"Connected", state);
}

extern "C" long rdp_host_desktop_size(void* handle, int* width, int* height) {
    auto client = static_cast<Host*>(handle)->client;
    HRESULT code = get_number(client, L"DesktopWidth", width);
    if (FAILED(code)) return code;
    return get_number(client, L"DesktopHeight", height);
}

extern "C" long rdp_host_reconnect(void* handle, unsigned int width, unsigned int height,
    const wchar_t* secret, int* status, const char** stage) {
    auto host = static_cast<Host*>(handle);
    int state = 0;
    *status = -1;
    *stage = "read connection status";
    HRESULT code = rdp_host_connection_state(handle, &state);
    if (FAILED(code)) return code;
    if (state != 0 && state != 1) {
        *status = -2;
        return S_OK;
    }
    *stage = "copy reconnect credential";
    CredentialBuffer credential(secret ? SysAllocString(secret) : nullptr);
    if (secret && !credential) return E_OUTOFMEMORY;
    if (state == 0) {
        auto client = host->client;
        client->AddRef();
        code = connect_with_size(host, client, width, height, std::move(credential), stage);
        client->Release();
        if (SUCCEEDED(code)) *status = 0;
        return code;
    }
    *stage = "schedule reconnect";
    if (!SetPropW(host->window, reconnect_property, host)) return E_FAIL;
    if (!SetTimer(host->window, reconnect_timer, 100, finish_reconnect)) {
        RemovePropW(host->window, reconnect_property);
        return E_FAIL;
    }
    host->reconnect_width = width;
    host->reconnect_height = height;
    host->reconnect_credential = std::move(credential);
    host->reconnect_deadline = GetTickCount64() + 8000;
    *stage = "disconnect for resize";
    auto client = host->client;
    const HWND window = host->window;
    client->AddRef();
    code = invoke(client, L"Disconnect", DISPATCH_METHOD, nullptr, nullptr);
    client->Release();
    if (GetPropW(window, reconnect_property) != host) return E_ABORT;
    if (FAILED(code)) {
        cancel_reconnect(host);
        return code;
    }
    host->reconnect_armed = true;
    *status = 0;
    return S_OK;
}

extern "C" long rdp_host_present(void* handle, int visible, int x, int y, int width, int height) {
    auto host = static_cast<Host*>(handle);
    if (!IsWindow(host->window)) return E_HANDLE;
    if (!visible) {
        ShowWindow(host->window, SW_HIDE);
        if (host->overlay_region) {
            if (!SetWindowRgn(host->window, nullptr, TRUE)) return E_FAIL;
            host->overlay_region = false;
        }
        return S_OK;
    }
    DPI_AWARENESS_CONTEXT previous_dpi = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    if (!previous_dpi) return E_FAIL;
    BOOL positioned = SetWindowPos(host->window, HWND_TOP, x, y, width, height, SWP_NOACTIVATE | SWP_SHOWWINDOW);
    DWORD failure = positioned ? ERROR_SUCCESS : GetLastError();
    SetThreadDpiAwarenessContext(previous_dpi);
    if (!positioned) {
        HRESULT code = HRESULT_FROM_WIN32(failure);
        return FAILED(code) ? code : E_FAIL;
    }
    return S_OK;
}

extern "C" long rdp_host_overlay(void* handle, intptr_t parent, int enabled,
    int x, int y, int width, int height) {
    auto host = static_cast<Host*>(handle);
    HWND parent_window = reinterpret_cast<HWND>(parent);
    if (!IsWindow(host->window) || GetParent(host->window) != parent_window) return E_INVALIDARG;
    if (!enabled) {
        if (host->overlay_region && !SetWindowRgn(host->window, nullptr, TRUE)) return E_FAIL;
        host->overlay_region = false;
        return S_OK;
    }
    DPI_AWARENESS_CONTEXT previous_dpi = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    if (!previous_dpi) return E_FAIL;
    RECT host_rect, overlay_rect, intersection;
    HRESULT code = overlay_screen_rect(parent_window, x, y, width, height, &overlay_rect);
    if (SUCCEEDED(code) && !GetWindowRect(host->window, &host_rect)) code = E_FAIL;
    SetThreadDpiAwarenessContext(previous_dpi);
    if (FAILED(code)) return code;
    if (!IntersectRect(&intersection, &host_rect, &overlay_rect)) {
        if (host->overlay_region && !SetWindowRgn(host->window, nullptr, TRUE)) return E_FAIL;
        host->overlay_region = false;
        return S_OK;
    }
    HRGN region = CreateRectRgn(0, 0, host_rect.right - host_rect.left, host_rect.bottom - host_rect.top);
    HRGN hole = CreateRectRgn(intersection.left - host_rect.left, intersection.top - host_rect.top,
        intersection.right - host_rect.left, intersection.bottom - host_rect.top);
    if (!region || !hole) {
        if (region) DeleteObject(region);
        if (hole) DeleteObject(hole);
        return E_OUTOFMEMORY;
    }
    int result = CombineRgn(region, region, hole, RGN_DIFF);
    DeleteObject(hole);
    if (result == ERROR || !SetWindowRgn(host->window, region, TRUE)) {
        DeleteObject(region);
        return E_FAIL;
    }
    host->overlay_region = true;
    return S_OK;
}

extern "C" long rdp_host_reparent(void* handle, intptr_t parent, intptr_t destination) {
    auto host = static_cast<Host*>(handle);
    HWND old_parent = reinterpret_cast<HWND>(parent);
    HWND new_parent = reinterpret_cast<HWND>(destination);
    DWORD thread = GetCurrentThreadId();
    if (!IsWindow(host->window) || !IsWindow(old_parent) || !IsWindow(new_parent) ||
        GetParent(host->window) != old_parent || GetAncestor(new_parent, GA_ROOT) != new_parent ||
        GetWindowThreadProcessId(host->window, nullptr) != thread ||
        GetWindowThreadProcessId(old_parent, nullptr) != thread ||
        GetWindowThreadProcessId(new_parent, nullptr) != thread) return E_INVALIDARG;
    if (old_parent == new_parent) return S_OK;
    if (host->overlay_region) {
        if (!SetWindowRgn(host->window, nullptr, TRUE)) return E_FAIL;
        host->overlay_region = false;
    }
    SetLastError(ERROR_SUCCESS);
    HWND previous = SetParent(host->window, new_parent);
    if (!previous) {
        HRESULT code = HRESULT_FROM_WIN32(GetLastError());
        return FAILED(code) ? code : E_FAIL;
    }
    return S_OK;
}

extern "C" long rdp_clip_webview(intptr_t parent, void* active_host, int enabled,
    int x, int y, int width, int height) {
    HWND parent_window = reinterpret_cast<HWND>(parent);
    WebViewClip** entry = &webview_clips;
    while (*entry && (*entry)->parent != parent_window) entry = &(*entry)->next;
    if (!active_host) return restore_webview_clip(entry);
    if (!IsWindow(parent_window)) {
        restore_webview_clip(entry);
        return E_INVALIDARG;
    }
    HWND host_window = static_cast<Host*>(active_host)->window;
    if (!IsWindow(host_window) || GetParent(host_window) != parent_window) {
        restore_webview_clip(entry);
        return E_INVALIDARG;
    }
    HWND webview = FindWindowExW(parent_window, nullptr, L"WRY_WEBVIEW", nullptr);
    if (!webview || FindWindowExW(parent_window, webview, L"WRY_WEBVIEW", nullptr)) {
        restore_webview_clip(entry);
        return E_FAIL;
    }
    if (*entry && (*entry)->window != webview) {
        HRESULT code = restore_webview_clip(entry);
        if (FAILED(code)) return code;
    }

    RECT webview_rect, host_rect, intersection, overlay_rect;
    DPI_AWARENESS_CONTEXT previous_dpi = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    if (!previous_dpi) return E_FAIL;
    BOOL have_rects = GetWindowRect(webview, &webview_rect) && GetWindowRect(host_window, &host_rect);
    HRESULT overlay_code = enabled ? overlay_screen_rect(parent_window, x, y, width, height, &overlay_rect) : S_OK;
    SetThreadDpiAwarenessContext(previous_dpi);
    if (FAILED(overlay_code)) return overlay_code;
    if (!have_rects) {
        restore_webview_clip(entry);
        return E_FAIL;
    }
    if (!IsWindowVisible(host_window) || !IntersectRect(&intersection, &webview_rect, &host_rect)) {
        return restore_webview_clip(entry);
    }

    if (!*entry) {
        WebViewClip* clip = new (std::nothrow) WebViewClip{parent_window, webview, nullptr, nullptr};
        if (!clip) return E_OUTOFMEMORY;
        HRGN original = CreateRectRgn(0, 0, 0, 0);
        if (!original) { delete clip; return E_OUTOFMEMORY; }
        if (GetWindowRgn(webview, original) == ERROR) DeleteObject(original);
        else clip->original_region = original;
        *entry = clip;
    }

    HRGN region = CreateRectRgn(0, 0, webview_rect.right - webview_rect.left, webview_rect.bottom - webview_rect.top);
    HRGN viewport = CreateRectRgn(intersection.left - webview_rect.left, intersection.top - webview_rect.top,
        intersection.right - webview_rect.left, intersection.bottom - webview_rect.top);
    HRGN current = CreateRectRgn(0, 0, 0, 0);
    if (!region || !viewport || !current) {
        if (region) DeleteObject(region);
        if (viewport) DeleteObject(viewport);
        if (current) DeleteObject(current);
        return E_OUTOFMEMORY;
    }
    int result = SIMPLEREGION;
    RECT overlay_intersection;
    if (enabled && IntersectRect(&overlay_intersection, &intersection, &overlay_rect)) {
        HRGN overlay = CreateRectRgn(overlay_intersection.left - webview_rect.left, overlay_intersection.top - webview_rect.top,
            overlay_intersection.right - webview_rect.left, overlay_intersection.bottom - webview_rect.top);
        if (!overlay) result = ERROR;
        else {
            result = CombineRgn(viewport, viewport, overlay, RGN_DIFF);
            DeleteObject(overlay);
        }
    }
    if (result != ERROR && (*entry)->original_region) result = CombineRgn(region, region, (*entry)->original_region, RGN_AND);
    if (result != ERROR) result = CombineRgn(region, region, viewport, RGN_DIFF);
    DeleteObject(viewport);
    if (result == ERROR) {
        DeleteObject(region);
        DeleteObject(current);
        return E_FAIL;
    }
    bool unchanged = GetWindowRgn(webview, current) != ERROR && EqualRgn(region, current);
    DeleteObject(current);
    if (unchanged) {
        DeleteObject(region);
        return S_OK;
    }
    if (!SetWindowRgn(webview, region, TRUE)) {
        DeleteObject(region);
        return E_FAIL;
    }
    return S_OK;
}

extern "C" void rdp_host_destroy(void* handle) { destroy(static_cast<Host*>(handle)); }
