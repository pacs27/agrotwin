"""Every test runs with a user's folder of its own, never the real `~/agrotwin`."""

import atexit
import os
import shutil
import tempfile

# Before `agrotwin` is imported: `agrotwin.home` reads it once.
os.environ["AGROTWIN_HOME"] = tempfile.mkdtemp(prefix="agrotwin-home-")
atexit.register(shutil.rmtree, os.environ["AGROTWIN_HOME"], ignore_errors=True)
