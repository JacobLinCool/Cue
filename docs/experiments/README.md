# Experiments

These are the measurements behind the models that Cue offers on the user's own computer. They are small checks made to choose between options, not benchmarks. All were run offline in December 2026 on a Mac with an M5 Pro and 64 GB of memory.

| Question | Answer |
| --- | --- |
| [Which speech model?](#which-speech-model) | X-ASR. It is smaller than SenseVoice and more accurate on six of seven sets. |
| [Which model finds the sentence a note is about?](#which-model-finds-the-sentence) | d1-2B. It is more often right than the model built into macOS, and faster. |
| [Which model tidies up notes?](#which-model-tidies-up-notes) | Qwen3.5-4B, with MiniCPM5-2B for less memory. |
| [How much of the talk should a small model see?](#how-much-of-the-talk-should-a-small-model-see) | About ten sentences, with the relevant one marked. |
| [Why did the built-in model answer "1.0, 1.1, 1.2"?](#why-did-the-built-in-model-answer-10-11-12) | It read the output field `versions` as version numbers. |

**Not known:** how these models compare with Gemini on the same notes. We did not run Gemini on this set, so nothing here shows that a local model is as good as the cloud. That is one reason why the cloud comes first by default.

## Which speech model?

We compared small models that sherpa-onnx can run, on public recordings. The error rate counts wrong, missing and extra units, where a unit is a Chinese character or an English word, divided by the units in the reference. Lower is better and 0% is perfect. Punctuation, case and the difference between Traditional and Simplified characters are ignored.

| Speech | Clips | X-ASR (175 MB) | SenseVoice Small (240 MB) |
| --- | ---: | ---: | ---: |
| Mixed Chinese and English, read (TaiMECS) | 100 | **4.5%** | 6.3% |
| Mixed Chinese and English, conversation (ASCEND) | 341 | **11.3%** | 14.8% |
| Chinese, conversation (ASCEND) | 298 | **7.0%** | 8.6% |
| Mandarin from Taiwan, read (Common Voice) | 150 | **7.0%** | 7.6% |
| English, conversation (ASCEND) | 129 | **20.5%** | 22.8% |
| English, read (LibriSpeech) | 202 | **2.2%** | 3.6% |
| English, read (FLEURS) | 100 | 9.2% | **7.6%** |

X-ASR does best where Cue needs it most, in conversation and in speech that mixes both languages. It also wrote nothing when nobody spoke. It falls behind on FLEURS because it spells out numbers. With numbers rewritten as digits, which Cue does, the two are close. The table shows the output before that step.

Qwen3-ASR 0.6B made fewer errors on 15 mixed clips (3.7%, against 6.6% for SenseVoice), but was more than five times slower and about four times the download. We judged that too heavy for a backup.

## The notes used below

[`notes.json`](notes.json) has four invented talks of ten sentences, two in English and two in Chinese, and 32 hasty notes such as `2M enough?` or `量化 準確度掉多少`. For each note it gives the sentence that the note is about.

An AI assistant wrote the talks and the notes, and also judged the suggestions, knowing which model wrote them. The set is small, and real speech has recognition errors that these talks do not. Treat close results as ties.

## Which model finds the sentence?

The model gets a note and the ten sentences, and chooses one. Guessing would be right about 3 times in 32.

| Model | Right, times shown | Right, times left out | Time for each note |
| --- | ---: | ---: | ---: |
| d1-2B | 18 / 32 | **28 / 32** | about 0.06 s |
| Built into macOS | 12 / 32 | 24 / 32 | about 0.5 s |

Showing when each sentence was said made both models worse, as they tended to choose the last sentence. Local models therefore do not get the times. The built-in model also got simpler instructions in the second column, so for that model the gain is not from the times alone.

## Which model tidies up notes?

Each model wrote three versions of 16 of the notes, with the same instructions and only the relevant sentence of the talk. We counted how often the first version was about what the note asks.

| Model | First version on topic | Median time | Memory | Download |
| --- | ---: | ---: | ---: | ---: |
| Qwen3.5-4B | **15 / 16** | 0.62 s | 3.3 GB | 2.7 GB |
| MiniCPM5-2B | about 12 / 16 | 0.35 s | 2.0 GB | 1.6 GB |
| LFM3-1.7B | about 9 / 16 | **0.28 s** | **1.4 GB** | **1.1 GB** |

LFM3-1.7B often turned the speaker's sentence into a question and missed what the note asked. For `吵的地方可以用嗎` ("does it work in noisy places?") it asked whether it is good to reduce noise first. Qwen3.5-2B was also tried and gave mixed results. Neither is offered.

Being on topic is not the same as being right. For `beta schedule 多長` ("how long is the beta schedule?") Qwen3.5-4B wrote a fluent question about a beta release. The talk was about the beta in a loss function. This led to the next experiment.

## How much of the talk should a small model see?

At first, local models got only the sentence that the note was about, because the smaller ones copied from longer text. We asked whether that caused the beta mistake.

**The mistake comes from missing context.** We kept the note and the model the same, changed only how much of the talk was given, and ran each case five times. The table counts how often the first version took beta for the parameter.

| Given to the model | Qwen3.5-4B | MiniCPM5-2B |
| --- | ---: | ---: |
| The sentence alone | 0 / 5 | 0 / 5 |
| With one sentence on each side | 5 / 5 | 5 / 5 |
| All ten sentences | 5 / 5 | 5 / 5 |
| All ten, with the relevant one marked | 5 / 5 | 5 / 5 |

**Marking the sentence keeps the note on topic.** With ten unmarked sentences, Qwen3.5-4B drifted at times. It took `kappa?`, a note about how well annotators agree, for a question about beta. With the sentence marked, it asked about agreement again. Outputs: [Qwen3.5-4B](context-amount-qwen3.5-4b.txt), [MiniCPM5-2B](context-amount-minicpm5-2b.txt).

**With ten sentences, Qwen3.5-4B sometimes wrote Cantonese.** This happened in four of five runs of the beta note. That talk mentions Hakka, which may be the cause, but we did not test it. After the instructions asked for Chinese as written in Taiwan, it did not happen in 12 runs over the two notes most at risk.

**The final setup, with real choices.** We then ran all 32 notes with the sentence that d1-2B chose, including its four mistakes. Outputs: [Qwen3.5-4B](context-final-qwen3.5-4b.txt), [MiniCPM5-2B](context-final-minicpm5-2b.txt), where `now` is the old input and `new` the one that Cue uses today.

- *Qwen3.5-4B* fixed `beta schedule 多長` and `posterior collapse`, and was about as good on the rest. The median time went from 1.04 to 1.22 seconds, with both writers running at once.
- *MiniCPM5-2B* understood terms better but got worse on `finetune result?` and `客語腔調有分嗎`. In a later run through the app's own code it answered the Chinese beta note in English.
- *The model built into macOS* copied the talk more often when it saw all of it, in a check of 16 notes. It still gets one sentence.

**What remains.** A wrong choice of sentence still misleads the writer. For `kappa?`, d1-2B chose the sentence about releasing code on GitHub, and neither writer recovered the meaning.

## Why did the built-in model answer "1.0, 1.1, 1.2"?

Asked for three versions of a note, the model built into macOS often returned version numbers. Its output field was named `versions`. After we renamed the field `sentences` and described it, the same 16 notes gave real sentences. It still copies the talk or changes the language too often, so it is off by default for this work.

The names in an output format are part of the instructions.
