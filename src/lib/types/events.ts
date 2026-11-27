export interface ModelStateEvent {
  event_type: string;
  model_id?: string;
  model_name?: string;
  error?: string;
}

export interface RecordingErrorEvent {
  error_type: string;
  detail?: string;
}

export interface MeetingErrorEvent {
  kind:
    | "start_failed"
    | "stop_failed"
    | "transcription_failed"
    | "screenshot_failed";
  detail: string;
}
