# openai Python client smoke test (TASK-012). Usage: python tests/smoke_openai.py http://127.0.0.1:4747/v1
import sys
from openai import OpenAI
c = OpenAI(base_url=sys.argv[1], api_key="none")
ids = [m.id for m in c.models.list().data]
print("models:", ids)
s = c.chat.completions.create(model="granite", messages=[{"role":"user","content":"Say hello in 5 words."}], max_tokens=20, stream=True, stream_options={"include_usage": True})
text, usage = "", None
for ch in s:
    if ch.choices and ch.choices[0].delta.content: text += ch.choices[0].delta.content
    if ch.usage: usage = ch.usage
print("stream:", repr(text), "usage:", usage.completion_tokens if usage else None)
r = c.chat.completions.create(model="granite-4.0-h-tiny-Q4_K_M", messages=[{"role":"user","content":"2+2?"}], max_tokens=10)
print("non-stream:", repr(r.choices[0].message.content), "model:", r.model)
assert text and usage and r.choices[0].message.content
print("SMOKE OK")
