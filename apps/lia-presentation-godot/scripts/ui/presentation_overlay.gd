class_name PresentationOverlay
extends Control

## Local AC-010 interaction panel. It sends typed intents only; the Rust agent
## remains the conversation, memory, authorization, and desktop-operation owner.

var _state_machine: PresentationStateMachine
var _user_controls: UserControls
var _character_view: CharacterView
var _panel: PanelContainer
var _status: Label
var _reply: Label
var _chat_input: LineEdit
var _pause_button: Button
var _pin_button: Button
var _lock_button: Button
var _confirm_row: HBoxContainer
var _pending_confirmation_id: String = ""

func _ready() -> void:
	_build_controls()

func setup(
	state_machine: PresentationStateMachine,
	user_controls: UserControls,
	character_view: CharacterView
) -> void:
	_state_machine = state_machine
	_user_controls = user_controls
	_character_view = character_view
	_state_machine.state_changed.connect(_on_state_changed)
	_state_machine.outcome_displayed.connect(_on_outcome_displayed)
	_refresh_control_labels()

func _build_controls() -> void:
	var toggle := Button.new()
	toggle.text = "LIA controls"
	toggle.position = Vector2(14, 14)
	toggle.custom_minimum_size = Vector2(112, 34)
	toggle.pressed.connect(_toggle_panel)
	add_child(toggle)

	_panel = PanelContainer.new()
	_panel.position = Vector2(14, 56)
	_panel.size = Vector2(372, 390)
	_panel.visible = false
	_panel.mouse_filter = Control.MOUSE_FILTER_STOP
	var panel_style := StyleBoxFlat.new()
	panel_style.bg_color = Color("#151b27")
	panel_style.border_color = Color("#53617a")
	panel_style.set_border_width_all(1)
	panel_style.set_corner_radius_all(12)
	_panel.add_theme_stylebox_override("panel", panel_style)
	add_child(_panel)

	var column := VBoxContainer.new()
	column.add_theme_constant_override("separation", 8)
	_panel.add_child(column)

	_status = Label.new()
	_status.text = "Agent status: connecting"
	column.add_child(_status)

	_reply = Label.new()
	_reply.text = "Replies and memory results appear here."
	_reply.autowrap_mode = TextServer.AUTOWRAP_WORD_SMART
	_reply.custom_minimum_size.y = 48
	column.add_child(_reply)

	_chat_input = LineEdit.new()
	_chat_input.placeholder_text = "Message, or /memory save|show|delete …"
	_chat_input.max_length = ProtocolTypes.MAX_TEXT_BYTES
	_chat_input.text_submitted.connect(_submit_text)
	column.add_child(_chat_input)

	var submit := Button.new()
	submit.text = "Send"
	submit.pressed.connect(_submit_current_text)
	column.add_child(submit)

	var row := HBoxContainer.new()
	column.add_child(row)
	var stop := Button.new()
	stop.text = "Stop"
	stop.pressed.connect(_request_stop)
	row.add_child(stop)
	_pause_button = Button.new()
	_pause_button.pressed.connect(_toggle_pause)
	row.add_child(_pause_button)

	var controls := HBoxContainer.new()
	column.add_child(controls)
	_pin_button = Button.new()
	_pin_button.pressed.connect(_toggle_pin)
	controls.add_child(_pin_button)
	_lock_button = Button.new()
	_lock_button.pressed.connect(_toggle_lock)
	controls.add_child(_lock_button)
	var hide := Button.new()
	hide.text = "Hide character"
	hide.pressed.connect(_hide_controls)
	controls.add_child(hide)
	var show_character := Button.new()
	show_character.text = "Show character"
	show_character.pressed.connect(_show_character)
	controls.add_child(show_character)

	var quick_row := HBoxContainer.new()
	column.add_child(quick_row)
	var win_btn := Button.new()
	win_btn.text = "Window"
	win_btn.pressed.connect(func(): _submit_text("/window"))
	quick_row.add_child(win_btn)
	var cap_btn := Button.new()
	cap_btn.text = "Capabilities"
	cap_btn.pressed.connect(func(): _submit_text("/capabilities"))
	quick_row.add_child(cap_btn)
	var mem_btn := Button.new()
	mem_btn.text = "Memory"
	mem_btn.pressed.connect(func(): _submit_text("/memory show"))
	quick_row.add_child(mem_btn)
	var ptt_btn := Button.new()
	ptt_btn.text = "PTT demo"
	ptt_btn.pressed.connect(func(): _submit_text("/ptt token://voice/hello_lia"))
	quick_row.add_child(ptt_btn)

	_confirm_row = HBoxContainer.new()
	_confirm_row.visible = false
	column.add_child(_confirm_row)
	var approve_btn := Button.new()
	approve_btn.text = "Approve move"
	approve_btn.pressed.connect(_approve_pending)
	_confirm_row.add_child(approve_btn)
	var deny_btn := Button.new()
	deny_btn.text = "Deny move"
	deny_btn.pressed.connect(_deny_pending)
	_confirm_row.add_child(deny_btn)

func _toggle_panel() -> void:
	_panel.visible = not _panel.visible

func _submit_current_text() -> void:
	_submit_text(_chat_input.text)

func _submit_text(text: String) -> void:
	if _user_controls == null:
		return
	var error := _user_controls.submit_chat_text(text)
	if error == OK:
		_chat_input.clear()
		_status.text = "Agent status: request sent"
	else:
		_status.text = "Message not sent: check text and connection"

func _request_stop() -> void:
	if _user_controls != null:
		_user_controls.request_stop()
		_status.text = "Agent status: stop requested"

func _toggle_pause() -> void:
	if _user_controls == null or _state_machine == null:
		return
	if _state_machine.current_state == ProtocolTypes.PresentationState.PAUSED:
		_user_controls.request_resume()
	else:
		_user_controls.request_pause()

func _toggle_pin() -> void:
	if _user_controls == null:
		return
	_user_controls.toggle_pin()
	var window := get_window()
	if window != null:
		window.always_on_top = _state_machine.user_pinned
	_refresh_control_labels()

func _toggle_lock() -> void:
	if _user_controls == null:
		return
	_user_controls.toggle_lock()
	_refresh_control_labels()

func _hide_controls() -> void:
	if _user_controls != null:
		_user_controls.request_hide()
	_panel.visible = false
	if _state_machine != null:
		_state_machine.user_hidden = true
	if _character_view != null:
		_character_view.visible = false

func _show_character() -> void:
	if _character_view != null:
		_character_view.visible = true
	if _state_machine != null:
		_state_machine.user_hidden = false

func show_reply(_turn_id: String, text: String) -> void:
	_reply.text = text
	_status.text = "Agent status: reply received"
	_update_confirmation_prompt(text)

func _update_confirmation_prompt(text: String) -> void:
	var regex := RegEx.new()
	regex.compile("/approve\\s+(confirm-[A-Za-z0-9._:-]+)")
	var match_res := regex.search(text)
	if match_res != null:
		_pending_confirmation_id = match_res.get_string(1)
		if _confirm_row != null:
			_confirm_row.visible = true
	else:
		_pending_confirmation_id = ""
		if _confirm_row != null:
			_confirm_row.visible = false

func _approve_pending() -> void:
	if _pending_confirmation_id.is_empty():
		return
	var id := _pending_confirmation_id
	_pending_confirmation_id = ""
	if _confirm_row != null:
		_confirm_row.visible = false
	_submit_text("/approve %s" % id)

func _deny_pending() -> void:
	if _pending_confirmation_id.is_empty():
		return
	var id := _pending_confirmation_id
	_pending_confirmation_id = ""
	if _confirm_row != null:
		_confirm_row.visible = false
	_submit_text("/deny %s" % id)

func _on_state_changed(_old_state: ProtocolTypes.PresentationState, new_state: ProtocolTypes.PresentationState) -> void:
	_status.text = "Agent status: %s" % _state_label(new_state)
	_refresh_control_labels()

func _on_outcome_displayed(outcome: ProtocolTypes.OutcomeClass, action_id: String) -> void:
	var result := "unknown"
	match outcome:
		ProtocolTypes.OutcomeClass.VERIFIED_SUCCESS: result = "verified success"
		ProtocolTypes.OutcomeClass.VERIFIED_FAILURE: result = "verified failure"
		ProtocolTypes.OutcomeClass.UNKNOWN_OUTCOME: result = "unknown outcome"
		ProtocolTypes.OutcomeClass.DENIED: result = "denied"
		ProtocolTypes.OutcomeClass.UNSUPPORTED: result = "unsupported"
	_reply.text = "%s: %s" % [action_id, result]
	_status.text = "Operation outcome: %s" % result

func _refresh_control_labels() -> void:
	if _state_machine == null:
		return
	if _pause_button != null:
		_pause_button.text = "Resume" if _state_machine.current_state == ProtocolTypes.PresentationState.PAUSED else "Pause"
	if _pin_button != null:
		_pin_button.text = "Unpin" if _state_machine.user_pinned else "Pin"
	if _lock_button != null:
		_lock_button.text = "Unlock" if _state_machine.user_locked else "Lock"

func _state_label(state: ProtocolTypes.PresentationState) -> String:
	match state:
		ProtocolTypes.PresentationState.IDLE: return "ready"
		ProtocolTypes.PresentationState.LISTENING: return "listening"
		ProtocolTypes.PresentationState.SPEAKING: return "speaking"
		ProtocolTypes.PresentationState.PAUSED: return "paused"
		ProtocolTypes.PresentationState.DISCONNECTED: return "disconnected"
		ProtocolTypes.PresentationState.CONNECTING: return "connecting"
		ProtocolTypes.PresentationState.AWAITING_READY: return "syncing"
		_: return "degraded"
