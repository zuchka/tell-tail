"""Visible-screen checks for check_terminal.py --monitor (requires pyte)."""
import fcntl
import os
import signal
import struct
import termios
import time


def exercise(child, screen, master, slave, path, action, drain, check_alert):
    def write(data):
        if path:
            with path.open('ab') as log:
                log.write(data)
        else:
            child.stdin.write(data)
            child.stdin.flush()

    def expect(*parts, key=None):
        if key:
            os.write(master, key)
        deadline = time.monotonic() + 5
        while True:
            text = '\n'.join(screen.display)
            if all(part in text for part in parts):
                return text
            assert time.monotonic() < deadline and child.poll() is None, (parts, text)
            drain(.025)

    def resize(width, height):
        screen.resize(lines=height, columns=width)
        fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack('HHHH', height, width, 0, 0))
        child.send_signal(signal.SIGWINCH)

    expect('Following file' if path else 'stdin', 'Space Freeze')
    if action != 'signal':  # --from start reads the seeded line in the signal case.
        write(b'INFO first\n')
    expect('1 record this session', '100.00%')
    expect('FROZEN', 'Window ', 'Pending 0 B', key=b'\r')
    expect('LIVE', 'Space Freeze', key=b' ')
    write(b'ERROR sec')
    expect('Partial line')
    write(b'ond\nFATAL third\n')
    expect('ERROR second', 'FATAL third', '2 errors', '!')
    assert screen.display[5][31] == '!', screen.display
    assert screen.display[13] == '↑↓ Error   Enter Inspect            Space Freeze'
    if path:
        assert screen.buffer[5][31].fg == 'f0a398'
        assert screen.buffer[9][47].bg == '29312b'
    else:
        assert all(cell.fg == cell.bg == 'default'
                   for row in screen.buffer.values() for cell in row.values())

    expect('LIVE', key=b'\x1b[B')
    # Wait for the cursor itself, since the text can remain identical.
    deadline = time.monotonic() + 3
    while not screen.display[10].startswith('›'):
        assert time.monotonic() < deadline, screen.display
        drain(.025)
    pinned = expect('FROZEN', 'ERROR #2', 'ERROR second', 'Esc Back', key=b'\r')
    write(b'ERROR fourth\n')
    check_alert(4, 75)
    drain(.3)
    assert '\n'.join(screen.display) == pinned
    expect('FATAL #3', key=b'\x1b[C')
    expect('ERROR #2', key=b'\x1b[D')
    expect('Close help', key=b'?')
    expect('ERROR #2', key=b'\x1b')
    resize(47, 13)
    expect('Resize to 48')
    resize(48, 14)
    assert expect('ERROR #2', 'Space Live') == pinned
    frozen = expect('FROZEN', 'Enter Inspect', key=b'\x1b')
    assert 'fourth' not in frozen and screen.display[10].startswith('›')
    expect('LIVE', 'ERROR fourth', 'ERROR second', key=b' ')
    assert screen.display[11].startswith('›')
    expect('Fatal only', 'FATAL third', key=b'f')
    expect('ERROR fourth', key=b'f')
    if action == 'q':
        path.write_bytes(b'ERROR cut\n')
        expect('ERROR cut')
        expect('ERROR #5', key=b'\r')
        path.rename(path.with_suffix('.old'))
        expect('Now Waiting', 'FROZEN')
        path.write_bytes(b'ERROR rotated\n')
        expect('LIVE', 'ERROR rotated', key=b' ')
        return 6
    # The parent checks final counts, termios and exit status even in Inspect.
    expect('FROZEN', 'ERROR #4', key=b'\r')
    return 4
