"""One SSH invocation, read file names as data and leave no installed helper."""
import json
import os
import threading
import shutil
import subprocess
import sys
import tempfile
import zipfile

directory, marker, names, result = json.loads(sys.stdin.buffer.readline().decode("utf8"))
kind = result.rsplit(".", 1)[1].lower()
tool = shutil.which("rar") if kind == "rar" else shutil.which("7zz") or shutil.which("7z")
if kind != "zip" and not tool:
    sys.exit(77)
if not os.path.isfile(os.path.join(directory, marker)):
    sys.exit(77)
os.chdir(directory)


cancelled = threading.Event()


def watch_input():
    # EOF also reaches this thread when SSH disconnects.
    os.read(0, 1)
    cancelled.set()


threading.Thread(target=watch_input, daemon=True).start()


def check():
    if cancelled.is_set():
        raise InterruptedError("Cancelled")


def add(archive, name):
    check()
    if os.path.islink(name):
        raise ValueError("Cannot archive symbolic links")
    if os.path.isdir(name):
        archive.write(name)
        for child in os.listdir(name):
            add(archive, os.path.join(name, child))
    elif os.path.isfile(name):
        info = zipfile.ZipInfo.from_file(name)
        info.compress_type = zipfile.ZIP_DEFLATED
        with open(name, "rb") as source, archive.open(info, "w", force_zip64=info.file_size >= 2**31) as dest:
            while True:
                check()
                block = source.read(256 * 1024)
                if not block:
                    break
                dest.write(block)
    else:
        raise ValueError("Expected a regular file or folder")


print("READY")
try:
    with tempfile.TemporaryDirectory(dir=".", prefix=".tdesk-") as tmp:
        output = os.path.join(tmp, "archive." + kind)
        if kind == "zip":
            with zipfile.ZipFile(output, "x", compression=zipfile.ZIP_DEFLATED) as archive:
                for name in names:
                    add(archive, name)
        else:
            args = ["a", "-idq", "-ol"] if kind == "rar" else ["a", "-snl", "-spd"]
            with subprocess.Popen([tool, *args, output, *["./" + n for n in names]],
                                  stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                                  stderr=subprocess.DEVNULL) as child:
                try:
                    while child.poll() is None:
                        check()
                        try:
                            child.wait(0.2)
                        except subprocess.TimeoutExpired:
                            pass
                    if child.returncode:
                        raise ValueError("Archiver returned " + str(child.returncode))
                finally:
                    if child.poll() is None:
                        child.kill()
        check()
        os.link(output, result)
    print("DONE")
except Exception as exc:
    print("ERROR " + str(exc))
    sys.exit(1)
