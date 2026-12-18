"""Nektar's share of the GPU, for a card that can't hold a chat model and an image model's work
at once.

Before ComfyUI runs a workflow, it asks Nektar for the whole GPU (POST /gpu/free). When Nektar's
settings say to hand the GPU over (Settings → llama.cpp), Nektar waits for a chat reply in
progress to end, then frees llama.cpp's model, and answers. A chat that comes while ComfyUI has
work waits for it to finish, then asks ComfyUI to free its models. Side by side, Nektar answers at
once and frees nothing.

Nektar's address is NEKTAR_URL, by default http://127.0.0.1:8790. When Nektar doesn't answer,
the workflow runs at once: then it holds nothing on the GPU. A ComfyUI that reaches Nektar from
another machine, or through a name its proxy serves, sends an app's key (Settings → Apps in
Nektar) as NEKTAR_KEY; on Nektar's own machine it needs none.

Install: link this folder into ComfyUI's custom_nodes, and start ComfyUI again.
"""

import asyncio
import logging
import os
import urllib.error
import urllib.request

import execution

NEKTAR_URL = os.environ.get("NEKTAR_URL", "http://127.0.0.1:8790").rstrip("/")
NEKTAR_KEY = os.environ.get("NEKTAR_KEY", "").strip()
# a reply in progress may take minutes to end
WAIT_SECONDS = 600

# no nodes: this only asks Nektar before a workflow
NODE_CLASS_MAPPINGS = {}

log = logging.getLogger("nektar_gpu")


def free_gpu():
    """Asks Nektar for the GPU, and waits until it has freed it."""
    headers = {"Authorization": f"Bearer {NEKTAR_KEY}"} if NEKTAR_KEY else {}
    request = urllib.request.Request(
        f"{NEKTAR_URL}/gpu/free", data=b"", method="POST", headers=headers
    )
    try:
        with urllib.request.urlopen(request, timeout=WAIT_SECONDS) as reply:
            reply.read()
    except urllib.error.HTTPError as error:
        log.warning("Nektar couldn't free the GPU (HTTP %s): %s", error.code, error.read()[:300])
    except (urllib.error.URLError, OSError) as error:
        # Nektar isn't running, so it holds nothing
        log.debug("Nektar didn't answer: %s", error)


# Every workflow runs through execute_async; older ComfyUI runs it from execute.
_execute_async = execution.PromptExecutor.execute_async


async def execute_async(self, *args, **kwargs):
    # the wait blocks, so it waits beside the worker's event loop
    await asyncio.to_thread(free_gpu)
    return await _execute_async(self, *args, **kwargs)


execution.PromptExecutor.execute_async = execute_async
log.info("nektar_gpu: asks Nektar at %s for the GPU before each workflow", NEKTAR_URL)
