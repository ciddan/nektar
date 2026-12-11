# Skills

A system prompt applies to a whole chat; a skill applies when a message calls for it. Each skill
has a name, a description of when to use it, and instructions. Every request tells the model
each skill's name and description, about a line each, and gives it a `use_skill` tool. When a
message fits a skill, the model calls the tool with its name and gets the instructions back,
then answers following them. A dozen long skills cost little until one is used.

The reply says which skill it used, and whether the model or you chose it. To choose one
yourself, which suits a small model that chooses poorly, pick it under "Skill for this message"
in the message box's **+** menu; it applies to that message.

A loaded skill stays with the conversation: later turns are sent the call that loaded it and
its instructions, as they were then, before the reply that followed them. When the older
messages are summarized, the skills loaded in them go into the system prompt after the
summary. The model needs to handle tool calls, as it does for web search.
