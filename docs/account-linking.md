# How Roblox can link accounts

As of December 25, 2026. Roblox does not publish how it links accounts, so no list can be complete. This one covers everything found in Roblox's published statements and in Tonic's own code.

Each point says where it comes from:

- **Roblox:** Roblox says so itself.
- **Reported:** someone else's account of what Roblox said, not checked against the original.
- **Tonic:** read in this repository's code. None of it has been watched on the network, and Roblox's apps may collect more than the code shows.
- **Inferred:** follows from how things work, but nobody has stated or measured it.

## What Roblox says about linking

- It detects alternate accounts in real time. A game that bans someone can have their suspected alts banned too. It does not say which signals it uses, and says some alts may slip through. (Roblox, [Ban API announcement](https://devforum.roblox.com/t/introducing-the-ban-api-and-alt-account-detection/3039740))
- On the platform itself, it links accounts it is confident are alts and acts on them together for severe or repeated violations. It combines device, behavior and identity signals. A shared IP address or Wi-Fi alone is not enough, and repeated abuse from a shared setup makes action on all of it more likely. Alt-related bans may need ID verification in some regions. (Reported, [walkthroughs.net](https://walkthroughs.net/roblox-account-bans-alt-detection-appeals-explained), summarizing [this announcement](https://devforum.roblox.com/t/update-on-account-bans-alt-detection-and-appeals/4972565))

## What Roblox says it collects

All from its [Privacy and Cookie Policy](https://en.help.roblox.com/hc/en-us/articles/115004630823-Roblox-Privacy-and-Cookie-Policy), effective December 16, 2026. The policy does not say which of these it uses to link accounts.

### Network and device

- IP address, and the location worked out from it
- Device ID, or another identifier for your computer or phone
- MAC address (listed with login information in the Brazil section)
- Type of device or browser, and operating system
- Cookies and pixel tags, including how software is used on your device
- The site or source that sent you to Roblox

### Who you are

- Username, date of birth and gender if given
- Email address (and a hash of it in some cases) and phone number
- Name, billing address and payment details for purchases
- A selfie for age checks, and other biometric data you upload
- Account integrity checks done by outside companies, such as Persona
- Information from social media accounts
- Your phone's contacts, if you use the contact importer

### What you do

- Chat, forum posts and support requests
- Voice, if you use voice chat
- Game state, to find rule breaking
- Behavior while using your device, for security and safety
- Body movement in VR

## What that means between your own accounts

Things two accounts could have in common. All inferred from the lists above.

| Shared thing | Examples |
|---|---|
| Connection | Same home IP, same Wi-Fi, same times of day |
| PC | Same graphics card, processor, screen, memory, language |
| Contact details | Same or look-alike email, same phone number |
| Money | Same card, PayPal, billing address or gift card buyer |
| Identity checks | Same face or ID document |
| Other accounts | Same Discord or social media account connected |
| Social | Friending, following, trading, gifting, chatting, joining the same group |
| Play | Online together, joining the same servers, same games in the same order |
| Behavior | Chat style, how you move and click |
| Browser | Signing in to both on roblox.com in the same browser profile |

## What Tonic's two clients tell Roblox

### Android client (Tonic)

The app runs translated, so it only learns what Tonic answers.

| Detail | What it is told |
|---|---|
| Device name, maker, model | `Tonic`, the same on every PC |
| System | Android 13, kernel `5.10.0-cordial`, computer name `localhost` |
| Browser name (User-Agent) | The Roblox app token with the app's version, naming Tonic |
| Memory | 8 GB, fixed |
| Network type | `WIFI`, fixed |
| Processor | The real number of threads, not the model |
| Graphics card | Your real card, through Vulkan, with its name and IDs (inferred) |
| Screen | The real window size and display scale |
| Input | Whether there is a touchscreen, keyboard and mouse |
| Language and country | From Windows |

### Mac client

The app's code runs directly on your processor.

| Detail | What it is told |
|---|---|
| Model and system | `MacBookPro16,1`, macOS 13.6, the same on every PC |
| Computer name | `Tonic-Mac`, the same on every PC |
| User name | `Tonic-user`, the same on every PC |
| Folder paths | Without your Windows user name: Tonic's folder is reached through a drive letter of its own (not yet tried on Windows) |
| Account number | **Visible** in the paths (`accounts/2/mac`) |
| Processor | Real number of threads and features. The model name can be read from the processor itself (inferred) |
| Memory | The real amount |
| Graphics card | Your real card (inferred) |
| Drive | The volume serial number shows up in file information |
| Hardware ID and serial | None on Windows: they come from a Linux file that is not there (inferred) |
| MAC address | None: the list of network adapters is empty |

### In both

- **Roblox's own cookies** name the device as well as the account: `RBXAppDeviceIdentifier`, `RBXEventTrackerV2` (holds a browser ID) and `GuestData`. (Tonic)
- **In-app web pages**, such as human checks, run in Windows' web engine. A web page can learn about the browser, graphics and fonts. (Inferred)
- **Your IP address** reaches Roblox with every request.

## How each thing could link two accounts

Tonic tells the Roblox app these things when it asks. Whether the app then sends each one to Roblox's servers has not been checked, and Roblox does not say how it weighs any of them. **Every entry under "How it could link" is inferred.**

"Narrows to" says how much a value tells on its own: **you** (close to unique), **some** (shared by many people, but useful beside others), or **nobody** (the same for every Tonic user).

### Identifiers

| Thing | Client | How it could link accounts | Narrows to |
|---|---|---|---|
| IP address | Both | Accounts signing in or playing from one address, or taking turns on it | Some: a whole household or school can share one |
| `RBXAppDeviceIdentifier` | Both | The same value on two accounts means one install. Tonic keeps a separate one per account folder, so it carries over only between accounts used in the same folder | You |
| Browser ID in `RBXEventTrackerV2` | Both | As above, for Roblox's event tracking | You |
| `GuestData` | Both | A guest ID set before sign-in, which could tie the visit to whoever signs in next | You |
| Hardware ID and serial number | Neither | Would tie every account to one machine. Tonic gives none (inferred) | Not sent |
| MAC address | Neither | As above. Tonic gives none | Not sent |
| Drive volume serial | Mac | The same number under two accounts means the same drive | You |

### Names

| Thing | Client | How it could link accounts | Narrows to |
|---|---|---|---|
| `Tonic-Mac` and `Tonic-user` | Mac | Marks the client as Tonic, not which person. While few people run Tonic, the name itself narrows things a lot | Nobody, once many run Tonic |
| Account folder number, in folder paths | Mac | A path ending `accounts/2` says there is at least one other account folder | Some |
| Device name, maker and model `Tonic` | Android | As above | Nobody, once many run Tonic |
| `MacBookPro16,1`, macOS 13.6 | Mac | Marks the client as a Tonic-style Mac, not which person | Nobody |
| App name and version (User-Agent) | Both | Says which app and version | Nobody |

### Hardware and settings

These are weak one at a time. Together they form a fingerprint: the more that match, the more likely two accounts are on one PC.

| Thing | Client | How it could link accounts | Narrows to |
|---|---|---|---|
| Graphics card name and IDs | Both | Matching cards narrow the field, more so with a rare one | Some |
| Processor threads, features and model | Both get threads; Mac can read the model | Matching processors narrow it further | Some |
| Memory size | Mac (Android is told 8 GB) | Another matching detail | Some |
| Screen size and display scale | Both | Another matching detail | Some |
| Touchscreen, keyboard, mouse, controller | Both | Another matching detail | Some |
| Language and country | Both | Another matching detail | Some |
| Graphics and fonts seen by web pages | Both | A browser fingerprint, taken by human checks and sign-in pages | Some, often close to you |

### Behavior and what you give Roblox yourself

| Thing | How it could link accounts | Narrows to |
|---|---|---|
| When you play | Accounts that are online together, or never at the same time, day after day | Some |
| Where you go | The same games, servers and groups | Some |
| Each other | Friending, following, trading or gifting between your accounts | You |
| Chat and controls | How you type, move and click | Some |
| Email, phone number | The same or a look-alike one | You |
| Payment | The same card, PayPal, billing address or gift card buyer | You |
| Age or identity check | The same face or ID document | You |
| Connected Discord or social account | One account connected to two | You |

## What each account keeps to itself

In `%localappdata%\Tonic\accounts\<number>\`:

- Android: the sign-in, cookies, web data and Roblox's saved files
- Mac: the sign-in, web data, Roblox's saved files and cache

Signing out, in either client, closes it and clears everything that account saved for that client, so the next sign-in there starts with new cookies. The launcher's "Reset this account" does the same.

Shared by every account: Tonic's settings and FFlags, the mods folder and picked files, Fizz, and the downloaded Roblox apps.

## What separate folders do not change

The folders stop one account's sign-in and saved files reaching another. They change nothing about your connection, your hardware, your contact and payment details or how you play. Tonic does not fake or hide any of those. It does give every user the same device, computer and user names instead of the PC's own.

## Not known

- How much weight Roblox gives each signal
- What the apps send beyond what Tonic answers: their code is closed, and their traffic has not been studied here
- Whether Roblox treats an unofficial client differently
