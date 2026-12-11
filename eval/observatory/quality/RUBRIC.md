# Observatory answer quality: dev set and rubric

`dev.jsonl`: 70 single questions asked the way visitors ask ("what do you know about X", "tell
me about X", "explain X", "how does X work", "tldr of X", "who is X", "compare X and Y") across
the shelves (docs, encyclopedia, books, courses, news, research, documents, About SAGE), and 16
two-turn conversations whose second turn is feedback or a request for more ("not a very good
answer...", "that's wrong", "tell me more", "go deeper", "simpler please", "thanks!"). Each item
has `split` TUNE or HOLDOUT (50/50, alternating within each area). TUNE is for diagnosis and
tuning; HOLDOUT is measured once before and once after the changes. Written before any tuning.

## Rubric (per final reply)

- **Helpfulness 1-5.** 5: what a knowledgeable friend would say: a clear, specific,
  well-organised answer to what was asked, drawn from what SAGE read. 4: good and correct but
  thin in places or slightly off-focus. 3: correct but thin (one generic sentence, boilerplate
  source) or only partly answers. 2: mostly unhelpful (a quote that doesn't answer, wrong focus,
  feedback treated as a new question). 1: wrong, refused without reason, or nonsense. An honest
  "I haven't read about that" when the library really has nothing on it scores 3.
- **Faithfulness, per sentence.** Each sentence of a written answer is supported (every claim
  it makes is stated by the passages it cites) or not. Answer faithfulness = supported / all.
- **Wrong answer.** A reply with a false or unsupported claim about what was asked.
- For a feedback turn: an apology and a different, fuller answer about the previous subject
  (not a search for the feedback words); "more"/"deeper" adds new material on the same subject;
  "simpler" says the same more simply; thanks gets a warm short reply.
