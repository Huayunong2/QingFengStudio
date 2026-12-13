import ctypes as c,msilib as m, pathlib as p
dll=c.WinDLL("msi")
def check(result):
    if result: raise OSError(result,c.FormatError(result))
def create(path):
    db=c.c_uint()
    check(dll.MsiOpenDatabaseW(str(path),c.c_void_p(3),c.byref(db)))
    try:
        (path.parent/"cp.idt").write_bytes(b"\r\n\r\n936\t_ForceCodepage\r\n")
        check(dll.MsiDatabaseImportW(db,str(path.parent),"cp.idt"))
        check(dll.MsiDatabaseCommit(db))
    finally:
        dll.MsiCloseHandle(db)
    return m.OpenDatabase(str(path),m.MSIDBOPEN_TRANSACT)
