import os
import threading
from iii import InitOptions, register_worker

secret = os.getenv("EXAMPLE_SESSION_SECRET", "")
if len(secret) < 32:
    raise RuntimeError("EXAMPLE_SESSION_SECRET must contain at least 32 characters")

client = register_worker(os.environ["III_URL"], InitOptions(worker_name="ui"))
threading.Event().wait()
