"""Steps run against a server restarted over the database probe.py filled."""
import sys
sys.argv = sys.argv[:3]
exec(open(__file__.replace("restart.py", "lib.py")).read())
b1 = cmd("(m.bump)", "b1")
listen("r-listen-old", b1)
send("r-dup-old", b1)
local("r-bump", cmd("(m.bump)", "rb"))
send("r-send-new", cmd("(m.bump)", "rb2"))
listen("r-listen-new", cmd("(m.bump)", "rb2"))
local("r-describe", cmd('(describe-module "m")', "rd"))
