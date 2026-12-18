"""A clipboard for the tests alone.

Every window station has its own clipboard. Programs go to the user's (WinSta0) unless the station is named when
they are started, even if the one that starts them is in another. So it is named, and a program started that way is
asked where it is before any test pastes: the clipboard of whoever runs the tests is neither read nor written."""
import ctypes, ctypes.wintypes as w, os, sys, tempfile
import conpty

u = ctypes.WinDLL('user32', use_last_error=True)
k = ctypes.WinDLL('kernel32', use_last_error=True)
u.CreateWindowStationW.restype = u.CreateDesktopW.restype = u.GetProcessWindowStation.restype = w.HANDLE
u.CreateWindowStationW.argtypes = [w.LPCWSTR, w.DWORD, w.DWORD, ctypes.c_void_p]
u.CreateDesktopW.argtypes = [w.LPCWSTR, ctypes.c_void_p, ctypes.c_void_p, w.DWORD, w.DWORD, ctypes.c_void_p]
u.SetProcessWindowStation.argtypes = [w.HANDLE]
u.GetUserObjectInformationW.argtypes = [w.HANDLE, ctypes.c_int, ctypes.c_void_p, w.DWORD, ctypes.c_void_p]
u.SetClipboardData.argtypes = [w.UINT, w.HANDLE]
u.OpenClipboard.argtypes = [w.HWND]
k.GlobalAlloc.restype = w.HANDLE
k.GlobalAlloc.argtypes = [w.UINT, ctypes.c_size_t]
k.GlobalLock.restype = ctypes.c_void_p
k.GlobalLock.argtypes = k.GlobalUnlock.argtypes = [w.HANDLE]


def station():
    name = ctypes.create_unicode_buffer(256)
    u.GetUserObjectInformationW(u.GetProcessWindowStation(), 2, name, 512, None)
    return name.value


def private():
    """Move to a window station of our own, and have conpty start programs there. False if that cannot be had."""
    own = u.CreateWindowStationW(None, 0, 0x37F, None)
    if not own or not u.SetProcessWindowStation(own) or not u.CreateDesktopW('default', None, None, 0, 0x1FF, None):
        return False
    here = station()
    if not here or here.lower() == 'winsta0':
        return False
    conpty.DESKTOP = here + '\\default'
    fd, told = tempfile.mkstemp()
    os.close(fd)
    try:
        conpty.session(f'"{sys.executable}" -B "{os.path.abspath(__file__)}" "{told}"', [('', 1)], os.path.dirname(told), dict(os.environ), end='')
        with open(told, encoding='utf-8') as f:
            return f.read() == here
    finally:
        os.remove(told)


def put(text):
    assert station().lower() != 'winsta0', 'this is the clipboard of the user'
    data = text.encode('utf-16-le') + b'\0\0'
    h = k.GlobalAlloc(2, len(data))
    ctypes.memmove(k.GlobalLock(h), data, len(data))
    k.GlobalUnlock(h)
    assert u.OpenClipboard(None), ctypes.get_last_error()
    u.EmptyClipboard()
    assert u.SetClipboardData(13, h), ctypes.get_last_error()
    u.CloseClipboard()


if __name__ == '__main__':
    with open(sys.argv[1], 'w', encoding='utf-8') as f:
        f.write(station())
