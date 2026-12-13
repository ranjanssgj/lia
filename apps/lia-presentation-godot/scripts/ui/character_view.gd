class_name CharacterView
extends Control

## Visual representation controller for LIA presentation surface
## Implements AC-001, AC-007, and AC-010 visual behaviors

@export var character_name: String = "Lia"
@export var show_debug_placeholder: bool = true

var _state_machine: PresentationStateMachine
var _user_controls: UserControls
var _is_dragging: bool = false
var _drag_start_position: Vector2 = Vector2.ZERO

func setup(state_machine: PresentationStateMachine, user_controls: UserControls) -> void:
	_state_machine = state_machine
	_user_controls = user_controls

	_state_machine.state_changed.connect(_on_state_changed)
	_state_machine.outcome_displayed.connect(_on_outcome_displayed)
	_state_machine.emotion_updated.connect(_on_emotion_updated)
	_state_machine.pose_updated.connect(_on_pose_updated)
	_state_machine.attention_cue_triggered.connect(_on_attention_cue)
	queue_redraw()

## Draw a deliberately neutral placeholder until an approved character asset is
## selected. This keeps lifecycle and outcome feedback usable without bundling
## unreviewed artwork or implying that a production character has been chosen.
func _draw() -> void:
	if not show_debug_placeholder or _state_machine == null:
		return

	var center := Vector2(size.x * 0.5, size.y * 0.43)
	var accent := _state_color()
	var card := Rect2(Vector2(24, 20), Vector2(maxf(size.x - 48.0, 120.0), size.y - 40.0))
	draw_style_box(_panel_style(), card)

	# Simple geometric avatar, intentionally not presented as a final character.
	draw_circle(center + Vector2(0, -70), 35, Color("#f1c9a5"))
	draw_arc(center + Vector2(0, -77), 35, PI, TAU, 32, Color("#48536a"), 12.0, true)
	draw_colored_polygon(PackedVector2Array([
		center + Vector2(-54, 80), center + Vector2(-34, 2),
		center + Vector2(34, 2), center + Vector2(54, 80)
	]), Color("#8294b8"))
	draw_circle(center + Vector2(-12, -72), 3.0, Color("#263248"))
	draw_circle(center + Vector2(12, -72), 3.0, Color("#263248"))
	draw_line(center + Vector2(-7, -52), center + Vector2(7, -52), Color("#9f5b5b"), 2.0)

	var state_text := _state_label()
	draw_circle(Vector2(48, 55), 6.0, accent)
	draw_string(ThemeDB.fallback_font, Vector2(64, 60), state_text,
		HORIZONTAL_ALIGNMENT_LEFT, -1, 16, Color("#e9edf5"))
	draw_string(ThemeDB.fallback_font, Vector2(40, size.y - 48), character_name,
		HORIZONTAL_ALIGNMENT_LEFT, -1, 20, Color("#f4f6fb"))
	draw_string(ThemeDB.fallback_font, Vector2(40, size.y - 25), _detail_label(),
		HORIZONTAL_ALIGNMENT_LEFT, -1, 12, Color("#adb7c9"))
	if not _state_machine.current_attention_cue.is_empty():
		draw_circle(center + Vector2(58, -108), 7.0, Color("#f2cf72"))

func _gui_input(event: InputEvent) -> void:
	# User drag/reposition handling with placement precedence (AC-010)
	if event is InputEventMouseButton:
		var mb := event as InputEventMouseButton
		if mb.button_index == MOUSE_BUTTON_LEFT:
			if mb.pressed:
				# Cannot drag if user has locked position
				if _state_machine.user_locked:
					return
				_is_dragging = true
				_drag_start_position = mb.global_position
			else:
				if _is_dragging:
					_is_dragging = false
					_user_controls.request_reposition()
	elif event is InputEventMouseMotion and _is_dragging:
		var mm := event as InputEventMouseMotion
		var window := get_window()
		if window:
			window.position += Vector2i(mm.relative)

func _on_state_changed(old_state: ProtocolTypes.PresentationState, new_state: ProtocolTypes.PresentationState) -> void:
	match new_state:
		ProtocolTypes.PresentationState.DISCONNECTED:
			modulate = Color(0.6, 0.6, 0.6, 0.8) # Degraded / disconnected tint
		ProtocolTypes.PresentationState.IDLE:
			modulate = Color(1.0, 1.0, 1.0, 1.0)
		ProtocolTypes.PresentationState.LISTENING:
			modulate = Color(0.9, 0.95, 1.0, 1.0) # Attentive highlight
		ProtocolTypes.PresentationState.SPEAKING:
			modulate = Color(1.0, 1.0, 0.95, 1.0) # Conversational warmth
		ProtocolTypes.PresentationState.PAUSED:
			modulate = Color(0.7, 0.7, 0.8, 0.6) # Dimmed paused state
	queue_redraw()

func _on_outcome_displayed(outcome: ProtocolTypes.OutcomeClass, action_id: String) -> void:
	# Truthful outcome visualization: Strictly distinguishable indicators (AC-007)
	match outcome:
		ProtocolTypes.OutcomeClass.VERIFIED_SUCCESS:
			# Affirmative, confident visual feedback
			_flash_cue(Color(0.2, 0.8, 0.3, 1.0))
		ProtocolTypes.OutcomeClass.VERIFIED_FAILURE:
			# Explicit non-success indicator
			_flash_cue(Color(0.85, 0.3, 0.2, 1.0))
		ProtocolTypes.OutcomeClass.UNKNOWN_OUTCOME:
			# Visual caution, strictly distinguished from success
			_flash_cue(Color(0.9, 0.7, 0.1, 1.0))
		ProtocolTypes.OutcomeClass.DENIED:
			# Polite refusal cue
			_flash_cue(Color(0.7, 0.4, 0.7, 1.0))
		ProtocolTypes.OutcomeClass.UNSUPPORTED:
			# Neutral incapacity indicator
			_flash_cue(Color(0.5, 0.5, 0.6, 1.0))
	queue_redraw()

func _on_emotion_updated(emotion_id: String, intensity: float) -> void:
	# Expose only safe, bounded state as a redraw cue; character rigs can map
	# these values after an approved asset and expression schema are selected.
	queue_redraw()

func _on_pose_updated(pose_id: String) -> void:
	# The fallback has no rig. Keep the hook and refresh the visible status.
	queue_redraw()

func _on_attention_cue(cue_id: String) -> void:
	queue_redraw()

func _panel_style() -> StyleBoxFlat:
	var style := StyleBoxFlat.new()
	style.bg_color = Color("#171d2a")
	style.set_corner_radius_all(18)
	style.border_color = Color("#354158")
	style.set_border_width_all(1)
	return style

func _state_color() -> Color:
	if _state_machine == null:
		return Color("#8993a5")
	match _state_machine.current_state:
		ProtocolTypes.PresentationState.CONNECTING, ProtocolTypes.PresentationState.AWAITING_READY:
			return Color("#e8bd62")
		ProtocolTypes.PresentationState.IDLE:
			return Color("#78c79c")
		ProtocolTypes.PresentationState.LISTENING:
			return Color("#76b9ef")
		ProtocolTypes.PresentationState.SPEAKING:
			return Color("#d9a8e8")
		ProtocolTypes.PresentationState.PAUSED:
			return Color("#a4a9b5")
		_:
			return Color("#e58b83")

func _state_label() -> String:
	if _state_machine == null:
		return "STARTING"
	match _state_machine.current_state:
		ProtocolTypes.PresentationState.CONNECTING: return "CONNECTING"
		ProtocolTypes.PresentationState.AWAITING_READY: return "SYNCING"
		ProtocolTypes.PresentationState.IDLE: return "READY"
		ProtocolTypes.PresentationState.LISTENING: return "LISTENING"
		ProtocolTypes.PresentationState.SPEAKING: return "SPEAKING"
		ProtocolTypes.PresentationState.PAUSED: return "PAUSED"
		_: return "DISCONNECTED"

func _detail_label() -> String:
	if _state_machine == null:
		return "Presentation initializing"
	if not _state_machine.current_attention_cue.is_empty():
		return "Attention: %s" % _state_machine.current_attention_cue
	if _state_machine.current_state == ProtocolTypes.PresentationState.DISCONNECTED:
		return "Agent unavailable · retrying"
	return "Visual placeholder · character asset not configured"

func _flash_cue(color: Color) -> void:
	var tween := create_tween()
	if tween:
		tween.tween_property(self, "modulate", color, 0.15)
		tween.tween_property(self, "modulate", Color.WHITE, 0.35)
