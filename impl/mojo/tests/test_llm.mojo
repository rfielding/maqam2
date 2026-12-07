# LLM editing and questions: services.md 8 tests 1-14 (allowlist), 18-21 (splitting, minimizing,
# classification), 24-31 (score context, requests, credentials, errors, history), plus 3.9 and
# 3.10 flows through a fake seam (tool calls, research). Tests 15-17 (check-all and rollback
# applied to the App's timeline) belong to the App's tests: they need its command executor.

from num import nbytes
from timeline import App, Row
from tuning import Registry, parse_phrase
from http import Seam, FakeRoute
from http_text import bytes_of
from llm_reference import language_reference
from llm_prompt import (
    recognize_prompt, is_edit_request, needs_research, research_query, score_context, system_prompt,
    edit_prompt, empty_prompt_message, PROVIDER_CHATGPT, PROVIDER_CLAUDE,
)
from llm_edit import (
    split_command_text, minimize_commands, llm_refusal, ChatMessage, history_append, edit_history_result,
    applied_message, rollback_message, no_commands_message,
)
from llm import (
    LlmEnv, LlmJob, llm_start_refusal, asking_message, openai_body, anthropic_body, openai_messages,
    anthropic_messages, request_headers, find_desc, find_schema, apply_desc, apply_schema, openai_tool,
    anthropic_tool, llm_http_error,
)
from json_out import json_str
from tone3000 import TokenEnv


def expect(cond: Bool, what: String) raises:
    if not cond:
        raise Error("FAIL: " + what)


def expect_eq(got: String, want: String, what: String) raises:
    if got != want:
        raise Error("FAIL: " + what + "\n  got:  " + repr(got) + "\n  want: " + repr(want))


def expect_list(got: List[String], want: List[String], what: String) raises:
    var g = String()
    var w = String()
    for x in got:
        g += "[" + x + "]"
    for x in want:
        w += "[" + x + "]"
    expect_eq(g, w, what)


def appendix_a() raises -> String:
    var f = open("../../spec/behavior/commands.md", "r")
    var src = f.read()
    f.close()
    var a = src.find("## Appendix A. Language reference (normative text)")
    var s = src.find("```\n", a) + 4
    var e = src.find("\n```", s)
    return String(src[byte=s:e]) + "\n"


def refusal_of(cmd: String) -> String:
    """The App's parse error for phrase-shaped commands comes from parse_phrase."""
    var err = String()
    var t = cmd.split(" ")
    if String(t[0]) == "set" or String(t[0]) == "clockin":
        _ = parse_phrase(cmd, Registry(), err)
    return llm_refusal(cmd, err)


def all_ok(n: Int) -> List[Bool]:
    return List[Bool](length=n, fill=True)


def main() raises:
    # the reference text is commands.md Appendix A exactly
    expect_eq(language_reference(), appendix_a(), "language reference = Appendix A")

    # 1-11 allowed
    var allowed: List[String] = [
        "d bayati 4444", "e minor 43 r16", "j 0 else 3 2", "i 0 bpm 140", "edit 0 d hijaz 332", "x 0 1",
        "sym decay 0.999 drive 2 kanun 0.5 bass 0.5", "vcf mic cut 1200", "cut 800", "pingpong on", "cab vintage",
        "fx off", "create Foo 1/1 9/8 6/5 4/3", "delete Foo", "nam tone3000 12345 as foo",
        "nam pin https://example.com/a.nam as foo", "rot", "stop", "up 0", "down 1", "s 2", "bpm 90",
    ]
    for c in allowed:
        expect_eq(refusal_of(c), "", "allowed: " + c)
    # 12
    expect_eq(refusal_of("nam foo"), "✗ LLM returned `nam foo`, but NAM is live input state, not a score edit; import a real .nam file with `nam import FILENAME.nam as name`, then run `nam name` yourself", "12")
    # 13
    var refused: List[String] = ["save", "save x.mq", "load x.mq", "m", "m2", "q", "z 0", "pause", "start", "help", "ls", "audition d rast", "clear", "vol 0.5", "vol mic 0.5", "dry 20", "tuneto a4", "chatgpt: hi", "?", "quit"]
    for c in refused:
        expect_eq(refusal_of(c), "✗ LLM returned `" + c + "`, but LLM edits cannot run save/load/playback/system commands; ask it for score-edit commands only", "13: " + c)
    # 14
    expect_eq(refusal_of("set tempo 180"), "✗ LLM returned `set tempo 180`, which is not valid: unknown pitch 'set'; ask it to return maqam-live commands only", "14 set")
    expect_eq(refusal_of("clockin foo"), "✗ LLM returned `clockin foo`, which is not valid: unknown pitch 'clockin'; ask it to return maqam-live commands only", "14 clockin")
    expect_eq(no_commands_message(), "✗ the LLM did not return any commands; ask it to return maqam-live commands separated by semicolons or newlines", "zero commands")
    expect_eq(applied_message(2), "LLM applied 2 edit command(s)", "17 message")
    expect_eq(rollback_message("✗ x"), "✗ x; restored the previous phrases, so ask for a simpler edit or try again", "16 message form")

    # 18 splitting
    expect_list(split_command_text("sym on sym decay 0.999 drive 2"), ["sym on", "sym decay 0.999 drive 2"], "18a")
    expect_list(split_command_text("bpm 120; d rast 4 ;; e rast 4"), ["bpm 120", "d rast 4", "e rast 4"], "18b")
    expect_list(split_command_text("sym decay 0.9 tanbura on"), ["sym decay 0.9", "tanbura on"], "18c")
    expect_list(split_command_text("vcf mic cut 1 vcf bass cut 2"), ["vcf mic cut 1 vcf bass cut 2"], "18d")
    expect_list(split_command_text("sym on"), ["sym on"], "two tokens untouched")

    # 19, 20 minimizing
    var reg = Registry()
    var c19a: List[String] = ["e minor 43", "e minor 43", "e minor 43", "e minor 43"]
    expect_list(minimize_commands(c19a, 7, reg, all_ok(4)), ["e minor 43 r4"], "19a")
    var c19b: List[String] = ["e minor 332", "d major 332332", "e minor 332", "d major 332332", "e minor 332", "d major 332332"]
    expect_list(minimize_commands(c19b, 7, reg, all_ok(6)), ["e minor 332", "d major 332332", "j 7 3"], "19b")
    var c19c: List[String] = ["bpm 140", "e minor 332", "d major 332332", "e minor 332", "d major 332332"]
    expect_list(minimize_commands(c19c, 7, reg, all_ok(5)), ["bpm 140", "e minor 332", "d major 332332", "j 8 2"], "19c")
    var c19d: List[String] = ["e minor 332", "bpm 140", "e minor 332", "bpm 140"]
    expect_list(minimize_commands(c19d, 7, reg, all_ok(4)), c19d, "19d")
    var c20a: List[String] = ["e minor 43 r2", "e minor 43 r2", "e minor 43 r2", "e minor 43 r2"]
    expect_list(minimize_commands(c20a, 5, reg, all_ok(4)), ["e minor 43 r8"], "20a")
    var c20b: List[String] = ["d rast 4", "d rast 4", "d rast 4"]
    expect_list(minimize_commands(c20b, 5, reg, all_ok(3)), c20b, "20b")
    var c20c: List[String] = ["i 0 bpm 90", "d rast 4", "d rast 4", "d rast 4", "d rast 4"]
    expect_list(minimize_commands(c20c, 5, reg, all_ok(5)), ["i 0 bpm 90", "d rast 4 r16"], "20c")
    var c20d: List[String] = ["up 0", "a rast 4", "b rast 4", "a rast 4", "b rast 4"]
    expect_list(minimize_commands(c20d, 5, reg, all_ok(5)), ["up 0", "a rast 4", "b rast 4", "j 5 2"], "20d")
    var c20e: List[String] = ["nam pin https://x.test/a.nam as a", "a rast 4", "b rast 4", "a rast 4", "b rast 4"]
    expect_list(minimize_commands(c20e, 5, reg, all_ok(5)), ["nam pin https://x.test/a.nam as a", "a rast 4", "b rast 4", "j 6 2"], "20e")
    var c20f: List[String] = ["e minor 43 r16", "e minor 43 r16", "e minor 43 r16", "e minor 43 r16"]
    expect_list(minimize_commands(c20f, 5, reg, all_ok(4)), c20f, "20f")
    var bad = all_ok(4)
    bad[2] = False
    expect_list(minimize_commands(c19a, 7, reg, bad), c19a, "a parse failure keeps them")
    expect_list(["sym on", "d rast 4", "e rast 4", "j 6 2"], minimize_commands(["sym on", "d rast 4", "e rast 4", "d rast 4", "e rast 4"], 5, reg, all_ok(5)), "3.13 example 2")

    # 21 edit detection and research
    var p21: List[String] = ["let's add a d rast", "Please make it faster", "how do i add sym?", "how do i add sym? explain", "what is sym", "find a mesa tone and use it here", "find a mesa tone", "turn on sym", "turn off sym", "  add x", "can i have nam", "find a metallica amp model", "use a 5150 nam capture"]
    var e21: List[Bool] = [True, True, True, False, False, True, False, True, False, True, False, False, True]
    var r21: List[Bool] = [False, False, False, False, False, False, False, False, False, False, False, True, True]
    for i in range(len(p21)):
        expect(is_edit_request(p21[i]) == e21[i], "21 edit: " + p21[i])
        expect(needs_research(research_query(p21[i])) == r21[i], "21 research: " + p21[i])
    # research looks only at the performer's words of an edit prompt
    expect(not needs_research(research_query(edit_prompt("make it faster"))), "edit paragraph never triggers research")
    expect(needs_research(research_query(edit_prompt("use a 5150 nam capture"))), "edit words trigger research")

    # 3.1 recognition, 29
    var lp = recognize_prompt("Claude : add d rast")
    expect(lp.is_prompt and lp.provider == PROVIDER_CLAUDE and lp.prompt == "add d rast", "recognize claude")
    var lp2 = recognize_prompt("gpt:what")
    expect(lp2.is_prompt and lp2.provider == PROVIDER_CHATGPT and lp2.prompt == "what", "recognize gpt")
    expect(not recognize_prompt("d rast 4").is_prompt, "not a prompt")
    var lp3 = recognize_prompt("claude:")
    expect(lp3.is_prompt and nbytes(lp3.prompt) == 0, "29 empty prompt")
    expect_eq(empty_prompt_message(), "✗ type a question after the colon, like chatgpt: how do i set a vcf filter?", "29 message")

    # 24, 25 score context
    expect_eq(score_context(List[Row]()), "score is empty; time steps are sounding phrase repeat passes, not timeline rows", "24")
    var app = App()
    app.execute_line("bpm 140")
    app.execute_line("d bayati 43 r16")
    app.execute_line("e rast 332")
    app.execute_line("j 1 2")
    app.execute_line("vcf mic cut 1200 res 0.6")
    app.execute_line("c hijaz 4444 r2")
    app.execute_line("s 2")
    app.execute_line("stop")
    expect_eq(score_context(app.rows), "0: bpm 140  [control row; consumes no sounding time step]\n1: d bayati 43 r16  [time steps 0..15; 16 repeat pass(es); rhythm groups 43; 7 subdivisions per pass]\n2: e rast 332  [time steps 16..16; 1 repeat pass(es); rhythm groups 332; 8 subdivisions per pass]\n3: j 1 2  [jump row; restarts at id 1 for 2 passes; consumes no sounding time step]\n4: vcf mic cut 1200 res 0.6  [control row; consumes no sounding time step]\n5: c hijaz 4444 r2  [time steps 17..18; 2 repeat pass(es); rhythm groups 4444; 16 subdivisions per pass]\n6: s 2  [control row; consumes no sounding time step]\n7: stop  [control row; consumes no sounding time step]", "25")

    # 3.4: the reference's last line is followed by an empty line and then the context header
    var sp = system_prompt("CTX")
    expect(sp.startswith("You help with maqam-live, a terminal live-coding sequencer.\n\nmaqam-live command language reference\n"), "system prompt head")
    expect(sp.find("wrong\n\nCurrent score context:\nCTX\n\nLLM behavior:\n- The request includes") >= 0, "system prompt joints")
    expect(sp.endswith("audition, clear, vol, tuneto, or nam commands."), "system prompt tail")

    # 28 credentials
    var env = LlmEnv()
    expect_eq(llm_start_refusal(PROVIDER_CLAUDE, False, False, env), "✗ environment variable ANTHROPIC_API_KEY or CLAUDE_API_KEY needs to be set to talk to claude", "28 claude")
    expect_eq(llm_start_refusal(PROVIDER_CHATGPT, True, False, env), "✗ environment variable OPENAI_API_KEY needs to be set to ask chatgpt to edit", "28 chatgpt edit")
    expect_eq(llm_start_refusal(PROVIDER_CHATGPT, False, False, env), "✗ environment variable OPENAI_API_KEY needs to be set to talk to chatgpt", "chatgpt question")
    expect_eq(llm_start_refusal(PROVIDER_CLAUDE, True, False, env), "✗ environment variable ANTHROPIC_API_KEY or CLAUDE_API_KEY needs to be set to ask claude to edit", "claude edit")
    expect_eq(llm_start_refusal(PROVIDER_CLAUDE, True, True, env), "✗ already asking LLM; wait for the current answer, then try again", "busy edit")
    expect_eq(llm_start_refusal(PROVIDER_CLAUDE, False, True, env), "✗ already asking LLM", "busy question")
    expect_eq(asking_message(PROVIDER_CLAUDE, True), "asking claude for edits...", "27 waiting")
    expect_eq(asking_message(PROVIDER_CHATGPT, False), "asking chatgpt...", "asking question")

    # 26 chatgpt question body
    var ctx26 = "0: d bayati 4444  [time steps 0..0; 1 repeat pass(es); rhythm groups 4444; 16 subdivisions per pass]"
    var app26 = App()
    app26.execute_line("d bayati 4444")
    expect_eq(score_context(app26.rows), ctx26, "26 ctx")
    var hist = List[ChatMessage]()
    hist.append(ChatMessage("user", "what is sym?"))
    hist.append(ChatMessage("assistant", "sym controls sympathetics"))
    var e26 = LlmEnv()
    e26.openai_key = "k"
    var b26 = openai_body(e26.model(PROVIDER_CHATGPT), openai_messages(system_prompt(ctx26), hist, "how do i filter mic?"), False, True)
    var w26 = "{\"model\":\"gpt-4o-mini\",\"messages\":[{\"role\":\"system\",\"content\":" + json_str(system_prompt(ctx26)) + "},{\"role\":\"user\",\"content\":\"what is sym?\"},{\"role\":\"assistant\",\"content\":\"sym controls sympathetics\"},{\"role\":\"user\",\"content\":\"how do i filter mic?\"}],\"temperature\":0.2,\"tools\":[{\"type\":\"function\",\"function\":{\"name\":\"find_nam_captures\",\"description\":" + json_str(find_desc()) + ",\"parameters\":" + find_schema() + "}}],\"tool_choice\":\"auto\"}"
    expect_eq(b26, w26, "26 body")
    var h26 = request_headers(PROVIDER_CHATGPT, "k")
    expect(h26[0] == "Authorization: Bearer k" and h26[1] == "Content-Type: application/json", "26 headers")
    # 26 through the job and the fake seam: the URL, headers and body as sent
    var fk = Seam.fake()
    var r1 = FakeRoute("POST", "https://api.openai.com/v1/chat/completions", 200)
    r1.chunks.append(bytes_of("{\"choices\":[{\"message\":{\"role\":\"assistant\",\"content\":\"use  vcf mic\\n\\n cut 800\"}}]}"))
    fk.add_route(r1^)
    var te = TokenEnv("/nonexistent/auth.json")
    var j26 = LlmJob(fk, te, PROVIDER_CHATGPT, e26, system_prompt(ctx26), hist, "how do i filter mic?", False)
    j26.run()
    expect(j26.ok, "26 job ok: " + j26.err)
    expect_eq(j26.answer, "use vcf mic\ncut 800", "26 cleaned answer")
    expect_eq(fk.shared[].log[0], "POST https://api.openai.com/v1/chat/completions\nAuthorization: Bearer k\nContent-Type: application/json\nUser-Agent: maqam-live/1.1", "26 request line and headers")
    expect_eq(fk.shared[].bodies[0], w26, "26 body sent")

    # 27 claude edit body
    var e27 = LlmEnv()
    e27.anthropic_key = "k"
    e27.anthropic_model = "m1"
    var ep = edit_prompt("make it faster")
    expect(ep.startswith("User wants this edit:\nmake it faster\n\nThis is an action request:"), "27 EP")
    var ctx0 = score_context(List[Row]())
    var b27 = anthropic_body(e27.model(PROVIDER_CLAUDE), system_prompt(ctx0), anthropic_messages(List[ChatMessage](), ep), True)
    var w27 = "{\"model\":\"m1\",\"max_tokens\":500,\"system\":" + json_str(system_prompt(ctx0)) + ",\"messages\":[{\"role\":\"user\",\"content\":" + json_str(ep) + "}],\"tools\":[{\"name\":\"apply_maqam_commands\",\"description\":" + json_str(apply_desc()) + ",\"input_schema\":" + apply_schema() + "}],\"tool_choice\":{\"type\":\"tool\",\"name\":\"apply_maqam_commands\"}}"
    expect_eq(b27, w27, "27 body")
    var h27 = request_headers(PROVIDER_CLAUDE, "k")
    expect(h27[0] == "x-api-key: k" and h27[1] == "anthropic-version: 2023-06-01", "27 headers")
    var fc = Seam.fake()
    var rc = FakeRoute("POST", "https://api.anthropic.com/v1/messages", 200)
    rc.chunks.append(bytes_of("{\"content\":[{\"type\":\"tool_use\",\"id\":\"t1\",\"name\":\"apply_maqam_commands\",\"input\":{\"commands\":[\"bpm 140; d rast 4\",3]}}]}"))
    fc.add_route(rc^)
    var j27 = LlmJob(fc, te, PROVIDER_CLAUDE, e27, system_prompt(ctx0), List[ChatMessage](), ep, True)
    j27.run()
    expect(j27.ok, "27 job ok: " + j27.err)
    expect_list(j27.commands, ["bpm 140", "d rast 4"], "27 commands")
    expect(fc.shared[].bodies[0].find("\"k\"") < 0 and fc.shared[].log[0].find("x-api-key: k") >= 0, "key only in the header")

    # 30 HTTP 401
    var f30 = Seam.fake()
    var r30 = FakeRoute("POST", "https://api.anthropic.com/v1/messages", 401)
    r30.chunks.append(bytes_of("{\"error\":{\"message\":\"invalid  x-api-key\"}}"))
    f30.add_route(r30^)
    var j30 = LlmJob(f30, te, PROVIDER_CLAUDE, e27, "S", List[ChatMessage](), "what is a jins?", False)
    j30.run()
    expect_eq("✗ " + j30.err, "✗ LLM HTTP 401: invalid x-api-key; check the API key, model name, and account access, then try again", "30")
    # transport and parse failures
    var j31 = LlmJob(Seam.offline(), te, PROVIDER_CHATGPT, e26, "S", List[ChatMessage](), "hi", False)
    j31.run()
    expect_eq(j31.err, "LLM request failed: network disabled (MAQAM_OFFLINE); check your network connection and try again", "transport")
    var fe = Seam.fake()
    var re = FakeRoute("POST", "https://api.openai.com/v1/chat/completions", 200)
    re.chunks.append(bytes_of("{\"choices\":[{\"message\":{\"tool_calls\":[{\"function\":{\"name\":\"other\"}}]}}]}"))
    fe.add_route(re^)
    var je = LlmJob(fe, te, PROVIDER_CHATGPT, e26, "S", List[ChatMessage](), edit_prompt("add sym"), True)
    je.run()
    expect_eq(je.err, "chatgpt did not call apply_maqam_commands; ask again, or set OPENAI_MODEL to a model that supports tool calling", "chatgpt edit other tool")

    # claude question with a find_nam_captures call: the follow-up carries the tool definition
    var fq = Seam.fake()
    var q1 = FakeRoute("POST", "https://api.anthropic.com/v1/messages", 200)
    q1.chunks.append(bytes_of("{\"content\":[{\"type\":\"tool_use\",\"id\":\"u1\",\"name\":\"find_nam_captures\",\"input\":{\"query\":\"mesa\"}}]}"))
    fq.add_route(q1^)
    var dd = FakeRoute("GET", "https://duckduckgo.com/html/?q=mesa+Neural+Amp+Modeler+NAM+capture+download", 200)
    dd.chunks.append(bytes_of("<a href=\"https://a.test/m.nam\">M</a>"))
    fq.add_route(dd^)
    var jq = LlmJob(fq, te, PROVIDER_CLAUDE, e27, "S", List[ChatMessage](), "what is mesa", False)
    jq.run()
    # the same route answers the follow-up with another tool_use and no text: the "no text" error
    expect_eq(jq.err, "claude returned no text after NAM search; try again, or paste a direct .nam URL and run `nam import URL as name`", "claude follow-up no text")
    expect(len(fq.shared[].bodies) == 3, "two LLM requests and one search")
    expect(fq.shared[].bodies[2].find("\"tools\":[{\"name\":\"find_nam_captures\"") >= 0, "follow-up carries tools")
    expect(fq.shared[].bodies[2].find("\"tool_result\",\"tool_use_id\":\"u1\"") >= 0, "tool result sent")

    # 3.10 automatic research extends the prompt (and only the sent prompt)
    var fr = Seam.fake()
    var rr = FakeRoute("POST", "https://api.openai.com/v1/chat/completions", 200)
    rr.chunks.append(bytes_of("{\"choices\":[{\"message\":{\"content\":\"ok\"}}]}"))
    fr.add_route(rr^)
    var dd2 = FakeRoute("GET", "https://duckduckgo.com/html/?q=find+a+metallica+amp+model+Neural+Amp+Modeler+NAM+capture+download", 200)
    dd2.chunks.append(bytes_of("nothing"))
    fr.add_route(dd2^)
    var jr = LlmJob(fr, te, PROVIDER_CHATGPT, e26, "S", List[ChatMessage](), "find a metallica amp model", False)
    jr.run()
    expect(jr.ok, "research job ok: " + jr.err)
    expect(fr.shared[].bodies[1].find("find a metallica amp model\\n\\nmaqam-live already performed NAM capture research for this request:\\nNo NAM capture links were found for `find a metallica amp model`.") >= 0, "research text sent")

    # 31 history
    var h31 = List[ChatMessage]()
    var cmds31: List[String] = ["d major 332", "g major 332"]
    history_append(h31, edit_prompt("make a d major turnaround"), edit_history_result(cmds31, applied_message(2)))
    expect(h31[0].content.startswith("User wants this edit:\nmake a d major turnaround\n\n"), "31 user")
    expect_eq(h31[1].content, "Tool returned commands:\nd major 332\ng major 332\n\nApplication result:\nLLM applied 2 edit command(s)", "31 assistant")
    var h20 = List[ChatMessage]()
    for i in range(1, 21):
        history_append(h20, "q" + String(i), "a" + String(i))
    expect(len(h20) == 32 and h20[0].content == "q5" and h20[31].content == "a20", "31 bound")
    expect_eq(edit_history_result(cmds31, ""), "Tool returned commands:\nd major 332\ng major 332\n\nApplication result:\nLLM edit produced no visible result", "no visible result")
    print("test_llm: all passed")
