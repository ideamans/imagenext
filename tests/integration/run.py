#!/usr/bin/env python3
"""image/next integration tests: one catalogue of scenarios (scenarios/*.toml) run against every form this machine
can run, each with records auto / off / broken. See CONTRIBUTING.md (Integration tests)."""
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from driver.core import main  # noqa: E402

sys.exit(main())
