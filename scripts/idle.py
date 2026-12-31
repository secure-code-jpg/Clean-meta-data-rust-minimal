"""Report Linux idle CPU time and memory for the packaged app on the CI runner."""
from pathlib import Path
import os
import time

app = [p.parent for p in Path('/proc').glob('[0-9]*/comm')
       if p.is_file() and p.read_text().strip() == 'plain-clean']
if len(app) != 1:
    print('No unique application process for the optional idle sample')
else:
    def ticks():
        stat = (app[0] / 'stat').read_text().split()
        return int(stat[13]) + int(stat[14])

    start = time.monotonic()
    before = ticks()
    time.sleep(4)
    used = (ticks() - before) / os.sysconf('SC_CLK_TCK')
    elapsed = time.monotonic() - start
    print(f'Idle CPU over {elapsed:.1f} seconds = {100 * used / elapsed:.2f}% of one core')
    for field in (app[0] / 'status').read_text().splitlines():
        if field.startswith(('VmRSS:', 'VmHWM:', 'Threads:')):
            print(field)
