import ctypes
import os
import sys

ctypes.CDLL(None).prctl(0x59616D61, -1)
os.execv(sys.argv[1], sys.argv[1:])
