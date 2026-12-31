#include <pty.h>
#include <stdio.h>
#include <stdlib.h>
#include <unistd.h>
#include <time.h>
#include <poll.h>
#include <fcntl.h>
static double now(){struct timespec t;clock_gettime(CLOCK_MONOTONIC,&t);return t.tv_sec+t.tv_nsec/1e9;}
int main(int c,char**v){int m;struct winsize w={30,100,0,0};double busy=atof(v[2]);if(!forkpty(&m,0,0,&w)){execlp("cat","cat",v[1],v[1],v[1],v[1],(char*)0);}
 fcntl(m,F_SETFL,O_NONBLOCK);static char b[1<<17];double t=now(),in=0;long n,tot=0,calls=0,again=0;
 for(;;){double a=now();n=read(m,b,sizeof b);in+=now()-a;if(n>0){tot+=n;calls++;if(busy>0){double e=now()+n/busy/1e6;while(now()<e);}}else if(n<0&&again<100000000){struct pollfd p={m,POLLIN,0};if(poll(&p,1,1000)<=0||(p.revents&POLLHUP&&!(p.revents&POLLIN)))break;again++;}else break;}
 t=now()-t;printf("%s, parser at %s MB/s: %.0f MB/s, %ld bytes a read, waits %ld, %.0f%% of time inside read\n",v[1]+(sizeof("/tmp/claude-1000/s/399291058989/scratchpad/bench/")-1),busy>0?v[2]:"infinite",tot/t/1e6,tot/calls,again,100*in/t);}
